//! Notices: the live region of an announced notice, a card's bullet lines and a centred notice's hosted content.

use craft_theme::variant::Tone;
use craft_ui::buttons::Button;
use craft_ui::contract::tooltip::DELAY;
use craft_ui::contract::{CommandSet, Politeness, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::display::Text;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::notices::{Notice, NoticeAction, NoticeCenter, NoticeEnd, NoticeId, NoticeLayout, PostedNotice, ToastStack};
use craft_ui::runtime::commands::{CommandState, Commands as _};
use craft_ui::runtime::env::WindowKey;
use craft_ui::runtime::memory::set_saved_value;
use craft_ui::runtime::toast::ToastId;
use craft_ui::style::TypeRole;
use craft_ui::testing::access::Declared;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::pointer::{self, moved};
use craft_ui::testing::{Fixture, trial};
use egui::{Id, Rect, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "noticeTrial")]
#[non_exhaustive]
enum NoticeCommand {
    #[command(label = "Generate")]
    Generate,
}

/// The title of an empty state is its top heading: level 0 as AccessKit counts, which a screen reader says as 1.
#[trial]
fn a_centred_notices_title_is_a_top_level_heading() {
    use craft_ui::contract::Role;
    let mut fixture = Fixture::new(|ui| {
        Notice::new(Tone::Neutral, "Drop pictures here").title("No pictures").layout(NoticeLayout::Centred).show(ui);
    });
    fixture.settle();
    let tree = fixture.tree();
    let headings: Vec<_> = fixture.by_role(Role::HEADING).iter().map(|title| (tree.name_of(title.node), tree.level_of(title.node))).collect();
    assert_eq!(headings, [(Some("No pictures"), Some(0))]);
}

#[trial]
fn a_disabled_command_action_takes_no_press() {
    const HINT: &str = "Open a document first";
    let actions = Rc::new(Cell::new((0_usize, 0_usize)));
    let fired = Rc::new(Cell::new(0_usize));
    let (seen, commands) = (actions.clone(), fired.clone());
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().show(ui, |ui, cx| {
            let out = Notice::new(Tone::Neutral, "Generate content")
                .layout(NoticeLayout::Centred)
                .automation_key("notice")
                .action(NoticeAction::command(NoticeCommand::Generate).part("generate"))
                .action(NoticeAction::new("Browse"))
                .show(ui);
            let (disabled, enabled) = seen.get();
            seen.set((disabled + usize::from(out.action == Some(0)), enabled + usize::from(out.action == Some(1))));
            while cx.take_command::<NoticeCommand>().is_some() {
                commands.set(commands.get() + 1);
            }
        });
        if ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the trial runs the frame twice");
        }
    });
    fixture.command_state(NoticeCommand::Generate, CommandState::new().enabled(false).hint(HINT));
    fixture.settle();
    let disabled = fixture.by_label("Generate").expect("the command action");
    assert_eq!(fixture.tree().find_key("notice.generate"), vec![disabled.node]);
    assert!(fixture.tree().is_disabled_key(disabled.node));
    assert!(!fixture.tree().declares_key(disabled.node, Declared::Click));
    fixture.frame(vec![pointer::moved(disabled.center())]);
    fixture.advance(craft_ui::contract::tooltip::DELAY).settle();
    assert!(fixture.texts().iter().any(|text| text.text == HINT), "the disabled reason is shown");
    fixture.click(&disabled).settle();
    fixture.key(egui::Key::Space, egui::Modifiers::NONE);
    fixture.key(egui::Key::Enter, egui::Modifiers::NONE).settle();
    assert_eq!(actions.get().0, 0, "the disabled action reports no press");
    assert_eq!(fired.get(), 0, "the disabled command does not fire");
    let enabled = fixture.by_label("Browse").expect("the enabled action");
    assert_eq!(fixture.tree().find_key("notice.action.1"), vec![enabled.node]);
    fixture.click(&enabled).settle();
    assert_eq!(actions.get().1, 1, "the enabled neighbour reports its press once");
}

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

/// A text hosted in a row notice that is too narrow for it wraps, and the actions stand below its last line.
#[trial]
fn a_row_notice_keeps_every_line_of_a_hosted_text() {
    for layout in [NoticeLayout::Inline, NoticeLayout::Card] {
        let hosted = "Check that the website is signed in as @mira.";
        let bounds = Rc::new(Cell::new(Rect::NOTHING));
        let rect = bounds.clone();
        let show = |width: f32| {
            let rect = rect.clone();
            let mut fixture = Fixture::new(move |ui| {
                let notice = Notice::new(Tone::Info, "Low").layout(layout).sizing(Sizing::FillWidth).action(NoticeAction::new("Buy"));
                rect.set(notice.content(Text::new(hosted), |_| ()).show(ui).response.rect);
            });
            fixture.window(Vec2::new(width, 240.0)).settle();
            let text = fixture.by_label(hosted).expect("the hosted text").rect;
            let action = fixture.by_label("Buy").expect("the action").rect;
            assert!(bounds.get().contains_rect(text), "{layout:?}: the text stands inside the notice");
            // An inline notice has room for the action beside its message.
            let beside = layout == NoticeLayout::Inline && action.bottom() <= text.top();
            assert!(beside || action.top() >= text.bottom(), "{layout:?}: the action covers no line of the text");
            let line = fixture.texts().iter().find(|painted| painted.text == hosted).expect("the painted text").rect.width();
            (text.height(), line)
        };
        let (one_line, wide) = show(600.0);
        // In a window as wide as the text only the padding of a card makes it wrap.
        let around = if layout == NoticeLayout::Card { wide + 4.0 } else { wide - 4.0 };
        for width in [around, 220.0] {
            let (height, _) = show(width);
            assert!(height > 1.5 * one_line, "{layout:?} at {width}: the text takes the height of its lines: {height}");
        }
    }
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

/// A card that fills the width takes its room's width and wraps its message there, so it is no taller than its lines.
#[trial]
fn a_card_that_fills_the_width_wraps_at_the_room() {
    use craft_ui::contract::Sizing;
    let size = |message: &str, room: f32, fills: bool| {
        let message = message.to_owned();
        let seen = Rc::new(Cell::new(Vec2::ZERO));
        let out = seen.clone();
        let mut fixture = Fixture::new(move |ui| {
            let card = Notice::new(Tone::Neutral, message.clone()).layout(NoticeLayout::Card);
            let card = if fills { card.sizing(Sizing::FillWidth) } else { card };
            out.set(card.show(ui).response.rect.size());
        });
        fixture.room(Vec2::new(room, 600.0)).settle();
        seen.get()
    };
    let long = "Couldn't read the file. ".repeat(20);
    for room in [240.0, 700.0] {
        assert_eq!(size("No recent files", room, true).x, room, "a short message");
        assert_eq!(size(&long, room, true).x, room, "a long message");
    }
    let (filled, plain) = (size(&long, 700.0, true), size(&long, 700.0, false));
    assert!(filled.y < plain.y, "the wider card holds the message in fewer lines: {filled:?} and {plain:?}");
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

/// A toast of a status tone draws its edge in a colour that stands out on its inverse card, in a light and a dark
/// theme at both contrasts: the tone's ink is tuned for the ordinary surfaces and washes out on the card.
#[trial]
fn a_toast_tone_edge_reads_on_the_card() {
    use craft_theme::{Contrast, Mode, Rgba, contrast_ratio};
    for mode in [Mode::Dark, Mode::Light] {
        for contrast in [Contrast::Standard, Contrast::High] {
            for tone in [Tone::Bad, Tone::Warn, Tone::Good, Tone::Info] {
                let mut fixture = Fixture::new(move |ui| {
                    Notice::new(tone, "").title("Display profile not used").layout(NoticeLayout::Toast).lines(["No profile"]).show(ui);
                });
                fixture.room(Vec2::new(600.0, 400.0));
                fixture.theme(mode, contrast).settle();
                let shapes = fixture.frame_shapes();
                let text = fixture.texts().iter().find(|run| run.text == "No profile").expect("the line is painted").rect;
                let smallest = |rects: &[(Rect, egui::Color32)]| {
                    rects
                        .iter()
                        .filter(|(rect, _)| rect.contains_rect(text))
                        .min_by(|a, b| a.0.area().total_cmp(&b.0.area()))
                        .map(|(_, color)| *color)
                };
                let (mut fills, mut edges) = (Vec::new(), Vec::new());
                rect_fills(&shapes, &mut fills);
                rect_edges(&shapes, &mut edges);
                let fill = smallest(&fills).expect("a card under the line");
                let edge = smallest(&edges).expect("an edge around the line");
                let ratio = contrast_ratio(Rgba::from(edge), Rgba::from(fill));
                assert!(ratio >= 3.0, "{mode:?} {contrast:?} {tone:?}: the edge reads at {ratio:.2}:1 ({edge:?} on {fill:?})");
            }
        }
    }
}

/// The rects drawn with an outline, each with its outline colour.
fn rect_edges(shapes: &[egui::Shape], out: &mut Vec<(Rect, egui::Color32)>) {
    for shape in shapes {
        match shape {
            egui::Shape::Vec(inner) => rect_edges(inner, out),
            egui::Shape::Rect(rect) if rect.stroke.width > 0.0 && rect.stroke.color.a() > 0 => out.push((rect.rect, rect.stroke.color)),
            _ => {}
        }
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

/// A toast's bullet lines and its "…and n more" line read at the 4.5:1 text minimum on the toast's card, in a light
/// and a dark theme at both contrasts.
#[trial]
fn a_toast_lines_read_on_the_card() {
    use craft_theme::{Contrast, Mode, Rgba, contrast_ratio};
    for mode in [Mode::Dark, Mode::Light] {
        for contrast in [Contrast::Standard, Contrast::High] {
            let mut fixture = Fixture::new(|ui| {
                let lines: Vec<String> = (1..=9).map(|n| format!("Warning {n}")).collect();
                Notice::new(Tone::Warn, "").title("Exported with 9 warnings").layout(NoticeLayout::Toast).lines(lines).show(ui);
            });
            fixture.room(Vec2::new(600.0, 400.0));
            fixture.theme(mode, contrast).settle();
            let shapes = fixture.frame_shapes();
            let mut fills = Vec::new();
            rect_fills(&shapes, &mut fills);
            for label in ["Warning 1", "\u{2026}and 1 more"] {
                let text = fixture.texts().iter().find(|run| run.text == label).expect("the line is painted").rect;
                let card = fills
                    .iter()
                    .filter(|(rect, _)| rect.contains_rect(text))
                    .min_by(|a, b| a.0.area().total_cmp(&b.0.area()))
                    .expect("a card under the line");
                let ink = text_color(&shapes, label).expect("the line's text color");
                let ratio = contrast_ratio(Rgba::from(ink), Rgba::from(card.1));
                assert!(ratio >= 4.5, "{mode:?} {contrast:?}: {label:?} reads at {ratio:.2}:1 ({ink:?} on {:?})", card.1);
            }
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

/// The size of a status card saying `text` in `role`, keeping room for a recording's countdown digit (Display) and its
/// phase words (Heading) when `reserve` is set.
fn status_card_size(text: &'static str, role: TypeRole, reserve: bool) -> Vec2 {
    let shown = Rc::new(Cell::new(Vec2::ZERO));
    let seen = Rc::clone(&shown);
    let mut fixture = Fixture::new(move |ui| {
        let card = craft_ui::display::StatusCard::new(text).role(role);
        let card = if reserve { card.reserve(TypeRole::Display, ["3"]).reserve(TypeRole::Heading, ["● Recording", "Post-roll"]) } else { card };
        seen.set(card.show(ui).rect.size());
    });
    fixture.settle();
    shown.get()
}

/// A status card that keeps room for the texts it says in turn, each in its own role, holds one size as its text
/// changes (a countdown's large digit, then its smaller post-roll words): as wide as its widest phase and as tall as its
/// tallest; with no reserve it hugs its text.
#[trial]
fn a_status_card_with_reserved_texts_holds_one_size() {
    let digit = status_card_size("3", TypeRole::Display, true);
    assert_eq!(digit, status_card_size("Post-roll", TypeRole::Heading, true), "the card keeps one size from the countdown to the post-roll");
    assert!(digit.x >= status_card_size("● Recording", TypeRole::Heading, false).x, "it is as wide as its widest phase alone: {digit:?}");
    assert!(digit.y >= status_card_size("3", TypeRole::Display, false).y, "it is as tall as its tallest phase alone: {digit:?}");
    assert!(status_card_size("Post-roll", TypeRole::Heading, false).y < digit.y, "the words alone make a shorter card than the reserved digit");
    assert!(status_card_size("3", TypeRole::Display, false).x < digit.x, "a card with no reserve hugs its digit");
}

/// A feature empty state (`EmptyStateLook::Feature`, FilmCraft's) sets its title larger and its buttons wider than the
/// standard one, and in a room narrower than those buttons keeps them inside it.
#[trial]
fn a_feature_empty_state_is_larger_than_a_standard_one_and_stays_in_its_room() {
    use craft_ui::notices::{CentredActions, EmptyStateLook};
    use craft_ui::runtime::env::with_env;
    let shown = |look: EmptyStateLook, room: Vec2| {
        let mut fixture = Fixture::new(move |ui| {
            with_env(
                ui,
                |overrides| {
                    overrides.values.set(look);
                },
                |ui| {
                    Notice::new(Tone::Neutral, "Create a caption track or import a caption file.")
                        .layout(NoticeLayout::Centred)
                        .centred_actions(CentredActions::Column)
                        .title("Add captions")
                        .action(NoticeAction::new("Create"))
                        .action(NoticeAction::new("Import"))
                        .show(ui);
                },
            );
        });
        fixture.room(room).settle();
        let title = fixture.by_label("Add captions").expect("the title").rect;
        let create = fixture.by_label("Create").expect("the first action").rect;
        let import = fixture.by_label("Import").expect("the second action").rect;
        (title, create, import)
    };
    let wide = Vec2::new(800.0, 600.0);
    let (standard_title, standard_button, _) = shown(EmptyStateLook::Standard, wide);
    let (feature_title, feature_button, feature_import) = shown(EmptyStateLook::Feature, wide);
    assert!(feature_title.height() > standard_title.height(), "a larger title: {feature_title:?} against {standard_title:?}");
    assert!(feature_button.width() > standard_button.width(), "wider buttons: {feature_button:?} against {standard_button:?}");
    assert!((feature_import.width() - feature_button.width()).abs() < 0.5, "as wide as each other");
    let narrow = Vec2::new(150.0, 400.0);
    let (_, create, import) = shown(EmptyStateLook::Feature, narrow);
    assert!(create.width() <= narrow.x && import.width() <= narrow.x, "no wider than the room {narrow:?}: {create:?} {import:?}");
    assert!(create.width() < feature_button.width(), "narrower than with room to spare: {create:?}");
}

/// An empty state with room for its two actions side by side stands them side by side by default, and one under the
/// other, as wide as each other, under `CentredActions::Column` (FilmCraft's).
#[trial]
fn a_column_empty_state_stacks_its_actions_where_a_row_one_sets_them_side_by_side() {
    use craft_ui::notices::CentredActions;
    for actions in [CentredActions::Row, CentredActions::Column] {
        let mut fixture = Fixture::new(move |ui| {
            Notice::new(Tone::Neutral, "Create a caption track or import a caption file.")
                .layout(NoticeLayout::Centred)
                .centred_actions(actions)
                .action(NoticeAction::new("Create"))
                .action(NoticeAction::new("Import captions file"))
                .show(ui);
        });
        fixture.room(Vec2::new(800.0, 600.0)).settle();
        let create = fixture.by_label("Create").expect("the first action").rect;
        let import = fixture.by_label("Import captions file").expect("the second action").rect;
        if actions == CentredActions::Column {
            assert!(import.top() >= create.bottom(), "stacked: {create:?} over {import:?}");
            assert!((import.width() - create.width()).abs() < 0.5, "as wide as each other: {create:?} {import:?}");
        } else {
            assert!(import.left() >= create.right() && (import.center().y - create.center().y).abs() < 0.5, "side by side");
        }
    }
}

/// How many link and button faces a card notice with one action shows, with `button_actions` set or not.
fn card_action_faces(buttons: bool) -> (usize, usize) {
    let mut fixture = Fixture::new(move |ui| {
        let notice =
            Notice::new(Tone::Good, "poster.png was saved to Pictures.").layout(NoticeLayout::Card).action(NoticeAction::new("Show in folder"));
        let _ = if buttons { notice.button_actions() } else { notice }.show(ui);
    });
    fixture.room(Vec2::new(600.0, 400.0)).settle();
    let links = fixture.styles_of(std::any::type_name::<craft_ui::buttons::Link>()).len();
    let buttons = fixture.styles_of(std::any::type_name::<Button<'static>>()).len();
    (links, buttons)
}

/// A card notice's actions are links by default, and push buttons under `Notice::button_actions` (a decision card, as
/// the toast stack shows `PostedNotice::card()`).
#[trial]
fn a_card_notices_actions_are_links_unless_it_asks_for_buttons() {
    let (links, buttons) = card_action_faces(false);
    assert!(links > 0 && buttons == 0, "by default the action is a link: {links} links, {buttons} buttons");
    let (links, buttons) = card_action_faces(true);
    assert!(links == 0 && buttons > 0, "with button actions the action is a button: {links} links, {buttons} buttons");
}

/// An inline notice with button actions sets them at its end on the middle line of its title and message together, and
/// a plain title takes the message's ink in place of the tone's.
#[trial]
fn an_inline_notice_centers_its_buttons_beside_a_plain_title() {
    let shown = |plain: bool| {
        let mut fixture = Fixture::new(move |ui| {
            let notice = Notice::new(Tone::Warn, "Samples load when you reconnect.").title("You're offline").action(NoticeAction::new("Try Again"));
            let _ = if plain { notice.plain_title() } else { notice }.button_actions().show(ui);
        });
        fixture.room(Vec2::new(600.0, 200.0)).settle();
        let ink = text_color(&fixture.frame_shapes(), "You're offline").expect("the title is painted");
        let run = |text: &str| fixture.texts().iter().find(|run| run.text == text).expect("the text is painted").rect;
        let text = run("You're offline").union(run("Samples load when you reconnect."));
        let button = fixture.by_role(craft_ui::contract::Role::BUTTON).first().expect("the action is a button").rect;
        (ink, text, button)
    };
    let (toned, ..) = shown(false);
    let (plain, text, button) = shown(true);
    assert_ne!(plain, toned, "the plain title leaves the tone to the icon");
    assert!(button.left() >= text.right(), "the button is beside the text: {button:?}, {text:?}");
    assert!((button.center().y - text.center().y).abs() <= 1.0, "on its middle line: {button:?}, {text:?}");
}

/// Beside its buttons an inline notice's text keeps at least half the notice's width; in a narrower notice the buttons
/// go under the text.
#[trial]
fn an_inline_notices_buttons_go_under_a_text_short_of_room() {
    let beside = |width: f32| {
        let mut fixture = Fixture::new(|ui| {
            let notice =
                Notice::new(Tone::Warn, "Samples load when you reconnect.").title("You're offline").action(NoticeAction::new("Connect Again"));
            let _ = notice.button_actions().show(ui);
        });
        fixture.room(Vec2::new(width, 300.0)).settle();
        let title = fixture.texts().iter().find(|run| run.text == "You're offline").expect("the title is painted").rect;
        let button = fixture.by_role(craft_ui::contract::Role::BUTTON).first().expect("the action is a button").rect;
        assert!(button.left() >= title.right() || button.top() >= title.bottom(), "at {width}: {button:?}, {title:?}");
        (button.left() >= title.right(), button.width())
    };
    let (wide, button) = beside(600.0);
    assert!(wide, "beside the text where there is room");
    // Room for the button and as much text, but not for half the width.
    let (narrow, _) = beside(button * 2.4);
    assert!(!narrow, "under the text where there is not");

    // Sized by its content, the notice is as wide as its text and its button on one line.
    let mut fixture = Fixture::new(|ui| {
        Row::new().show(ui, |ui, _| {
            let _ = Notice::new(Tone::Warn, "A font is missing").action(NoticeAction::new("Connect Again")).button_actions().show(ui);
            let _ = Notice::new(Tone::Warn, "A font is missing").id_salt("plain").show(ui);
        });
    });
    fixture.room(Vec2::new(600.0, 300.0)).settle();
    let texts = fixture.texts();
    let mut same = texts.iter().filter(|run| run.text == "A font is missing").map(|run| run.rect);
    let (text, line) = (same.next().expect("the notice's text is painted"), same.next().expect("the plain notice's text is painted"));
    let button = fixture.by_role(craft_ui::contract::Role::BUTTON).first().expect("the action is a button").rect;
    assert!(button.left() >= text.right(), "{button:?} beside {text:?}");
    assert!((text.height() - line.height()).abs() < 1.0, "on one line: {text:?}, {line:?}");
}

/// A dismiss button makes a one-line card no higher, and stands inside it. The one-line message keeps its place.
#[trial]
fn a_dismiss_button_leaves_a_one_line_card_its_height() {
    const MESSAGE: &str = "poster.png was saved.";
    let card = |dismiss: bool| {
        let rect = Rc::new(Cell::new(Rect::NOTHING));
        let seen = Rc::clone(&rect);
        let mut fixture = Fixture::new(move |ui| {
            let notice = Notice::new(Tone::Good, MESSAGE).layout(NoticeLayout::Card);
            seen.set(if dismiss { notice.dismiss() } else { notice }.show(ui).response.rect);
        });
        fixture.room(Vec2::new(600.0, 400.0)).settle();
        let message = fixture.texts().iter().find(|painted| painted.text == MESSAGE).expect("the message").rect;
        (rect.get(), message, fixture.by_label("Dismiss").map(|button| button.rect))
    };
    let ((plain, message, none), (with, message_beside, button)) = (card(false), card(true));
    let button = button.expect("the dismiss button");
    assert!(none.is_none());
    assert_eq!(with.height(), plain.height(), "{with:?} and {plain:?}");
    assert_eq!(message_beside.min.y, message.min.y);
    assert!(with.contains_rect(button), "{button:?} inside {with:?}");
    assert!((button.center().y - message.center().y).abs() < 1.0, "{button:?} on the line of {message:?}");
}

/// An action whose work runs keeps its words and the focus, shows a spinner, is busy to a screen reader and takes no
/// press.
#[trial]
fn a_loading_action_shows_its_words_and_a_spinner_and_takes_no_press() {
    let loading = Rc::new(Cell::new(false));
    let taken = Rc::new(Cell::new(0_usize));
    let (on, count) = (Rc::clone(&loading), Rc::clone(&taken));
    let mut fixture = Fixture::new(move |ui| {
        let action = NoticeAction::new("Refresh").loading(on.get());
        let out = Notice::new(Tone::Warn, "The balance is not available.").layout(NoticeLayout::Card).button_actions().action(action).show(ui);
        count.set(count.get() + usize::from(out.action.is_some()));
    });
    fixture.room(Vec2::new(600.0, 400.0)).settle();
    let paths = |fixture: &mut Fixture| fixture.frame_shapes().iter().filter(|shape| matches!(shape, egui::Shape::Path(_))).count();
    let busy = |fixture: &Fixture| fixture.tree().update().nodes.iter().any(|(_, node)| node.label() == Some("Refresh") && node.is_busy());
    let still = paths(&mut fixture);
    assert!(!busy(&fixture));
    let refresh = fixture.by_label("Refresh").expect("the action");
    fixture.click(&refresh).settle();
    assert_eq!(taken.get(), 1);
    let focused = fixture.key(egui::Key::Tab, egui::Modifiers::NONE).settle().focused();
    assert!(focused.is_some(), "Tab stops on the action");

    loading.set(true);
    fixture.settle();
    assert_eq!(fixture.focused(), focused, "the focus stays while the work starts");
    assert_eq!(paths(&mut fixture), still + 1, "the spinner's arc");
    assert!(busy(&fixture) && fixture.texts().iter().any(|painted| painted.text == "Refresh"), "{:?}", fixture.texts());
    fixture.key(egui::Key::Enter, egui::Modifiers::NONE).settle();
    assert_eq!(fixture.focused(), focused);
    let refresh = fixture.by_label("Refresh").expect("the action at work");
    fixture.click(&refresh).settle();
    assert_eq!(taken.get(), 1, "neither a click nor Enter starts it again");
}

/// A card's buttons are alike, but for the one that asks to be the primary button.
#[trial]
fn a_cards_primary_action_is_filled_and_the_one_beside_it_is_not() {
    let fills = |primary: bool| {
        let mut fixture = Fixture::new(move |ui| {
            let retry = NoticeAction::new("Try Again");
            let retry = if primary { retry.primary() } else { retry };
            let card = Notice::new(Tone::Warn, "The file is locked.").layout(NoticeLayout::Card).button_actions();
            card.action(retry).action(NoticeAction::new("Skip")).show(ui);
        });
        fixture.room(Vec2::new(600.0, 400.0)).settle();
        let styles = fixture.styles_of(std::any::type_name::<Button<'static>>());
        let fills: std::collections::HashSet<_> =
            styles.iter().filter_map(|style| style.looks.surface.as_ref()).map(|surface| format!("{:?}", surface.fill.off.rest)).collect();
        fills.len()
    };
    assert_eq!((fills(false), fills(true)), (1, 2));
}

/// The rect a centred notice takes in a 600 by 400 room, with `Sizing::Fill` set or not.
fn centred_rect(fill: bool) -> Rect {
    let seen = Rc::new(Cell::new(Rect::NOTHING));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let notice = Notice::new(Tone::Neutral, "No clip selected").layout(NoticeLayout::Centred);
        let notice = if fill { notice.sizing(craft_ui::contract::Sizing::Fill) } else { notice };
        let rect = notice.show(ui).response.rect;
        if !ui.is_sizing_pass() {
            out.set(rect);
        }
    });
    fixture.room(Vec2::new(600.0, 400.0)).settle();
    seen.get()
}

/// A centred notice keeps the size of its content unless its caller asks it to fill (an empty state standing in for
/// a panel): `layout(Centred)` sets no sizing of its own.
#[trial]
fn a_centred_notice_fills_its_room_only_when_asked() {
    let (own, filled) = (centred_rect(false), centred_rect(true));
    assert!(own.height() < filled.height() - 1.0, "unasked, the notice is as tall as its content: {own:?} against {filled:?}");
}

/// The height a stack holding a centred empty-state notice measures at `width`, and the height its notice then shows
/// at when the stack is shown that wide.
fn centred_notice_in_column(width: f32) -> (f32, f32) {
    const MESSAGE: &str = "Select a text object to edit its character attributes, then change them here.";
    let sizes = Rc::new(Cell::new((0.0_f32, 0.0_f32)));
    let out = Rc::clone(&sizes);
    let mut fixture = Fixture::new(move |ui| {
        let body = |ui: &mut egui::Ui, _: &mut craft_ui::contract::BodyCx<'_>| {
            Notice::new(Tone::Neutral, MESSAGE).title("No text selected").layout(NoticeLayout::Centred).show(ui).response.rect
        };
        let measured = Stack::new().measure_in(ui, craft_behavior::Proposal::Width(width), body).y;
        let room = Rect::from_min_size(ui.cursor().min, Vec2::new(width, 600.0));
        let shown = Stack::new().show_at(ui, room, body).inner.map_or(0.0, |rect| rect.height());
        if !ui.is_sizing_pass() {
            out.set((measured, shown));
        }
    });
    fixture.room(Vec2::new(800.0, 600.0)).settle();
    sizes.get()
}

/// A centred notice measured in a column narrower than its reading width wraps onto the lines it shows there, so a
/// container that sizes itself from that measure (a flyout fitting its panel) is tall enough for the notice.
#[trial]
fn a_centred_notice_measures_the_lines_it_shows_in_a_narrow_column() {
    let (wide_measured, wide_shown) = centred_notice_in_column(600.0);
    let (measured, shown) = centred_notice_in_column(160.0);
    assert!(shown > wide_shown + 1.0, "the narrow column wraps the message onto more lines: {shown} against {wide_shown}");
    assert!(wide_measured >= wide_shown - 0.5, "the wide column measures the notice it shows: {wide_measured} against {wide_shown}");
    assert!(measured >= shown - 0.5, "the narrow column measures the lines it shows: {measured} against {shown}");
}

/// What a decision card shows under `look`: the title's and the message's text rects, the two actions' rects, the
/// title's type role, the actions' surface and the tokens' stack, inline and item gaps.
#[allow(clippy::type_complexity)]
fn decision_card(look: craft_ui::notices::NoticeCardLook) -> ([Rect; 4], TypeRole, Option<craft_ui::style::SurfaceLook>, (f32, f32, f32)) {
    use craft_ui::runtime::env::with_env;
    let gaps = Rc::new(Cell::new((0.0_f32, 0.0_f32, 0.0_f32)));
    let seen = gaps.clone();
    let mut fixture = Fixture::new(move |ui| {
        let space = craft_ui::runtime::env::Env::of(ui).tokens.space.gap;
        seen.set((space.stack, space.inline, space.item));
        with_env(
            ui,
            |overrides| {
                overrides.values.set(look);
            },
            |ui| {
                let _ = Notice::new(Tone::Neutral, "An earlier start failed with the default graphics.")
                    .title("Safe graphics mode: software")
                    .layout(NoticeLayout::Card)
                    .button_actions()
                    .action(NoticeAction::new("Use Default Graphics"))
                    .action(NoticeAction::new("Close"))
                    .show(ui);
            },
        );
    });
    fixture.room(Vec2::new(600.0, 400.0)).settle();
    let texts = fixture.texts();
    let rect_of = |needle: &str| texts.iter().find(|run| run.text.contains(needle)).map(|run| run.rect).expect("the text is painted");
    let (title, message) = (rect_of("Safe graphics"), rect_of("An earlier start"));
    let first = fixture.by_label("Use Default Graphics").expect("the first action").rect;
    let second = fixture.by_label("Close").expect("the second action").rect;
    let notice = fixture.styles_of(std::any::type_name::<Notice<'static>>()).into_iter().next().expect("the notice resolved its style");
    let role = notice.looks.texts.first().expect("the title look").role;
    let button = fixture.styles_of(std::any::type_name::<Button<'static>>()).into_iter().next().expect("the action resolved its style");
    ([title, message, first, second], role, button.looks.surface.clone(), gaps.get())
}

/// A decision card keeps its strong title right over the message by default; under `NoticeCardLook::Window`
/// (FilmCraft's) it reads as a small window: the title in the body type an item gap over the message, the stack and
/// inline gaps over the actions, the stack gap between them, and the actions in the field's box with its edge.
#[trial]
fn a_window_card_spaces_its_title_and_actions_and_frames_its_buttons_as_fields() {
    use craft_ui::notices::NoticeCardLook;
    let ([title, message, first, _], role, surface, _) = decision_card(NoticeCardLook::Standard);
    assert_eq!(role, TypeRole::BodyStrong, "the standard card's title is strong");
    assert!((message.min.y - title.max.y).abs() < 1.0, "the standard title {title:?} stands right over the message {message:?}");
    let standard_lead = first.min.y - message.max.y;
    let standard_fill = surface.map(|surface| surface.fill.off.rest);

    let ([title, message, first, second], role, surface, (stack, inline, item)) = decision_card(NoticeCardLook::Window);
    assert_eq!(role, TypeRole::Body, "the window card's title is in the body type");
    assert!((message.min.y - title.max.y - item).abs() < 1.0, "an item gap ({item}) between title {title:?} and message {message:?}");
    assert!(first.min.y - message.max.y >= stack + inline - 0.5, "the stack and inline gaps over the actions: {message:?} {first:?}");
    assert!(first.min.y - message.max.y > standard_lead, "more room over the actions than the standard card's {standard_lead}");
    assert!((second.min.x - first.max.x - stack).abs() < 0.5, "a stack gap ({stack}) between the actions: {first:?} {second:?}");
    let surface = surface.expect("the action has a surface");
    assert!(surface.border.is_some(), "the field's edge frames the action");
    assert_ne!(Some(surface.fill.off.rest), standard_fill, "the field's well, not the push face, fills the action");
}

/// The shadows a notice of `layout` and `tone` casts under `look`, and the strokes round the rect it takes.
fn shadows_and_edges(look: craft_ui::notices::NoticeCardLook, layout: NoticeLayout, tone: Tone) -> (usize, Vec<(Rect, egui::Color32)>) {
    let rect = Rc::new(Cell::new(Rect::NOTHING));
    let seen = Rc::clone(&rect);
    let mut fixture = Fixture::new(move |ui| {
        craft_ui::runtime::env::with_env(
            ui,
            |overrides| {
                overrides.values.set(look);
            },
            |ui| seen.set(Notice::new(tone, "You have 3 credits.").layout(layout).show(ui).response.rect),
        );
    });
    fixture.room(Vec2::new(600.0, 400.0)).settle();
    let rects: Vec<_> =
        fixture.frame_shapes().into_iter().filter_map(|shape| if let egui::Shape::Rect(rect) = shape { Some(rect) } else { None }).collect();
    let card = rect.get();
    let edge = |shape: &&egui::epaint::RectShape| {
        shape.stroke.width > 0.0
            && shape.stroke.color.a() > 0
            && shape.rect.expand(1.0).contains_rect(card)
            && card.expand(1.0).contains_rect(shape.rect)
    };
    let edges = rects.iter().filter(edge).map(|shape| (shape.rect, shape.stroke.color)).collect();
    (rects.iter().filter(|shape| shape.blur_width > 0.0).count(), edges)
}

/// A flat card (`NoticeCardLook::Flat`) casts no shadow and keeps the standard card's place and edge, in a tone and
/// without one. A toast keeps its shadow under the same setting.
#[trial]
fn a_flat_card_keeps_the_standard_edge_and_casts_no_shadow() {
    use craft_ui::notices::NoticeCardLook::{Flat, Standard};
    for tone in [Tone::Neutral, Tone::Bad] {
        let (standard, flat) = (shadows_and_edges(Standard, NoticeLayout::Card, tone), shadows_and_edges(Flat, NoticeLayout::Card, tone));
        assert!(standard.0 > 0, "{tone:?}: the standard card casts a shadow");
        assert_eq!(flat.0, 0, "{tone:?}: the flat card casts none");
        assert_eq!((flat.1.len(), &flat.1), (1, &standard.1), "{tone:?}: one edge, the standard card's");
    }
    assert!(shadows_and_edges(Flat, NoticeLayout::Toast, Tone::Neutral).0 > 0, "a toast keeps its shadow");
}

/// Under a theme with bevels a flat card has the standard card's ring, line for line.
#[trial]
fn a_flat_card_keeps_the_standard_bevel() {
    use craft_theme::{Contrast, Mode, ThemeId};
    use craft_ui::notices::NoticeCardLook::{Flat, Standard};
    let ring = |look| {
        let mut fixture = Fixture::new(move |ui| {
            let set = |overrides: &mut craft_ui::runtime::env::Overrides| {
                overrides.values.set(look);
            };
            craft_ui::runtime::env::with_env(ui, set, |ui| {
                Notice::new(Tone::Neutral, "You have 3 credits.").layout(NoticeLayout::Card).show(ui);
            });
        });
        fixture.room(Vec2::new(600.0, 400.0));
        fixture.theme_id(ThemeId::parse("craft.classic").expect("a theme id")).theme(Mode::Light, Contrast::Standard).settle();
        let lines = fixture.frame_shapes().into_iter().filter_map(|shape| match shape {
            egui::Shape::Mesh(mesh) if mesh.texture_id == egui::TextureId::default() => {
                Some(mesh.vertices.iter().map(|vertex| (vertex.pos, vertex.color)).collect::<Vec<_>>())
            }
            _ => None,
        });
        lines.collect::<Vec<_>>()
    };
    let standard = ring(Standard);
    assert!(!standard.is_empty(), "the theme gives the standard card a bevel");
    assert_eq!(ring(Flat), standard, "the flat card has the same one");
}

/// A toast that asks for a decision floats over the window as a card, so it keeps its shadow where the cards in panels
/// are flat.
#[trial]
fn a_decision_toast_keeps_its_shadow_where_cards_are_flat() {
    use craft_ui::notices::NoticeCardLook::{self, Flat, Standard};
    use craft_ui::runtime::toast::{self, Toast, ToastKind};
    let shadows = |look: NoticeCardLook| {
        let mut fixture = Fixture::new(move |ui| {
            let set = |overrides: &mut craft_ui::runtime::env::Overrides| {
                overrides.values.set(look);
            };
            craft_ui::runtime::env::with_env(ui, set, |ui| ToastStack::show(ui, &WindowKey::main(), ui.max_rect()));
        });
        fixture.room(Vec2::new(800.0, 600.0)).motion(craft_behavior::MotionMode::Off).settle();
        toast::post(fixture.ctx(), &WindowKey::main(), Toast::new("The file changed on disk.").kind(ToastKind::Decision));
        fixture.settle();
        assert!(fixture.texts().iter().any(|run| run.text.contains("changed on disk")), "{look:?}: the toast shows");
        fixture.frame_shapes().iter().filter(|shape| matches!(shape, egui::Shape::Rect(rect) if rect.blur_width > 0.0)).count()
    };
    let standard = shadows(Standard);
    assert!(standard > 0, "a decision casts a shadow");
    assert_eq!(shadows(Flat), standard, "the flat look does not take it");
}
