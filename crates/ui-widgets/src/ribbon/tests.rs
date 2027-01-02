use super::*;

use crate::font_box::{FontBox, FontBoxLabels, FontBoxStyle};

fn frame(ctx: &egui::Context, frame: RibbonFrame, captions: bool) -> (Rect, Vec<Rect>) {
    let style = RibbonStyle::from_visuals(&egui::Visuals::light());
    let mut outer = Rect::NOTHING;
    let mut groups = Vec::new();
    let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 200.0))), ..Default::default() };
    let mut full = ctx.run_ui(input, |ui| {
        let r = Ribbon::new(&style).frame(frame).captions(captions).show(ui, |ui| {
            for caption in ["Clipboard", "Font", "Paragraph"] {
                let before = ui.cursor().min.x;
                RibbonGroup::new(caption, &style).launcher("More").show(ui, |ui| {
                    ui.allocate_exact_size(vec2(40.0, 20.0), Sense::hover());
                });
                groups.push(Rect::from_min_max(egui::pos2(before, 0.0), egui::pos2(ui.cursor().min.x, 0.0)));
            }
        });
        outer = r.response.rect;
    });
    full.textures_delta.clear();
    (outer, groups)
}

/// Two groups with the same caption get a launcher each, not one shared interaction.
#[test]
fn groups_with_the_same_caption_keep_their_launchers_apart() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let style = RibbonStyle::from_visuals(&egui::Visuals::light());
    let mut full = ctx.run_ui(egui::RawInput::default(), |ui| {
        Ribbon::new(&style).captions(true).show(ui, |ui| {
            for _ in 0..2 {
                RibbonGroup::new("Font", &style).launcher("More").show(ui, |ui| {
                    ui.allocate_exact_size(vec2(40.0, 20.0), Sense::hover());
                });
            }
        });
    });
    full.textures_delta.clear();
    let update = full.platform_output.accesskit_update.expect("accesskit is on");
    let launchers: Vec<_> = update.nodes.iter().filter(|(_, n)| n.label() == Some("More")).map(|(id, _)| *id).collect();
    assert_eq!(launchers.len(), 2, "{launchers:?}");
    assert_ne!(launchers[0], launchers[1]);
}

/// A ribbon partly inside a clipped panel paints its contents only where the panel allows.
#[test]
fn the_ribbon_keeps_the_parent_clip() {
    let ctx = egui::Context::default();
    let style = RibbonStyle::from_visuals(&egui::Visuals::light());
    let parent = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(120.0, 200.0));
    let mut clip = Rect::NOTHING;
    let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 200.0))), ..Default::default() };
    let mut full = ctx.run_ui(input, |ui| {
        ui.set_clip_rect(parent);
        Ribbon::new(&style).show(ui, |ui| clip = ui.clip_rect());
    });
    full.textures_delta.clear();
    assert!(parent.contains_rect(clip), "{clip:?} reaches past {parent:?}");
}

#[test]
fn captions_add_their_row_and_a_card_adds_its_margin() {
    let ctx = egui::Context::default();
    let style = RibbonStyle::from_visuals(&egui::Visuals::light());
    let (with, _) = frame(&ctx, RibbonFrame::Card { margin: 4.0 }, true);
    let (without, _) = frame(&ctx, RibbonFrame::Card { margin: 4.0 }, false);
    let (flush, _) = frame(&ctx, RibbonFrame::Flush, false);
    assert_eq!(with.height() - without.height(), style.label_band);
    assert_eq!(without.height(), style.content_height + PAD_Y * 2.0 + 4.0);
    assert_eq!(flush.height(), style.content_height + PAD_Y * 2.0 + 1.0);
}

#[test]
fn groups_follow_each_other_and_are_at_least_as_wide_as_their_caption() {
    let ctx = egui::Context::default();
    let (_, groups) = frame(&ctx, RibbonFrame::Flush, true);
    assert_eq!(groups.len(), 3);
    for pair in groups.windows(2) {
        assert!((pair[0].right() - pair[1].left()).abs() < 0.5, "groups are contiguous: {pair:?}");
    }
    // "Paragraph" plus the launcher is wider than the 40 px of content.
    assert!(groups[2].width() > 40.0 + GROUP_PAD * 2.0);
}

#[test]
fn a_caption_bound_group_leaves_the_launcher_its_own_room() {
    // Width comes from the caption here (the content is narrower): caption text plus the launcher
    // plus the padding on both sides, so the centred text ends before the launcher starts.
    let ctx = egui::Context::default();
    let (_, groups) = frame(&ctx, RibbonFrame::Flush, true);
    let style = RibbonStyle::from_visuals(&egui::Visuals::light());
    let text = ctx.fonts_mut(|f| f.layout_no_wrap("Paragraph".to_string(), FontId::proportional(style.caption_font), style.caption).size().x);
    let group = groups[2];
    assert!((group.width() - (text + LAUNCHER_W + GROUP_PAD * 2.0)).abs() < 0.5, "{group:?}");
    let text_right = group.left() + (group.width() - LAUNCHER_W) / 2.0 + text / 2.0;
    let launcher_left = group.right() - 9.0 - 7.0;
    assert!(text_right <= launcher_left, "caption ends at {text_right}, launcher starts at {launcher_left}");
}

fn g(natural: f32, compact: f32) -> fit::Group {
    fit::Group::measured(natural, None, compact)
}

/// A ribbon row at `width` with `measured` planed from an earlier frame; returns the card's rect
/// and each group's level and width.
fn planned_row(ctx: &egui::Context, width: f32, measured: Option<&[fit::Group]>) -> (Rect, Vec<(Level, f32)>) {
    let style = RibbonStyle::from_visuals(&egui::Visuals::light());
    let mut outer = Rect::NOTHING;
    let mut seen = Vec::new();
    let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 200.0))), ..Default::default() };
    let mut full = ctx.run_ui(input, |ui| {
        let mut ribbon = Ribbon::new(&style).frame(RibbonFrame::Flush).captions(true);
        if let Some(groups) = measured {
            ribbon = ribbon.groups(groups);
        }
        let r = ribbon.show(ui, |ui| {
            for caption in ["Clipboard", "Font", "Paragraph"] {
                let before = ui.cursor().min.x;
                let resp = RibbonGroup::new(caption, &style).launcher("More").show(ui, |ui| {
                    ui.allocate_exact_size(vec2(40.0, 20.0), Sense::hover());
                });
                seen.push((resp.level, ui.cursor().min.x - before));
            }
        });
        outer = r.response.rect;
    });
    full.textures_delta.clear();
    (outer, seen)
}

#[test]
fn a_row_that_fits_keeps_every_group_in_its_natural_rows() {
    let groups = [g(100.0, 40.0), g(120.0, 50.0)];
    let plan = fit::plan(&groups, 220.0, 0.0, fit::Collapse::FirstMisfit);
    assert_eq!(plan.levels, vec![Level::Natural, Level::Natural]);
    assert!((plan.used - 220.0).abs() < 0.01, "{plan:?}");
    assert!(!plan.overflow);
}

#[test]
fn the_first_group_that_does_not_fit_and_the_rest_fold_to_one_row() {
    let groups = [g(100.0, 40.0), g(100.0, 40.0), g(100.0, 40.0)];
    let fits = fit::plan(&groups, 300.0, 0.0, fit::Collapse::FirstMisfit);
    assert_eq!(fits.levels, vec![Level::Natural, Level::Natural, Level::Natural]);
    let one = fit::plan(&groups, 260.0, 0.0, fit::Collapse::FirstMisfit);
    assert_eq!(one.levels, vec![Level::Natural, Level::Natural, Level::Compact]);
    // The folded suffix counts against the budget: a 120-point row holds all three folded groups
    // exactly, so the natural prefix gives way instead of overflowing the card.
    let folded = fit::plan(&groups, 120.0, 0.0, fit::Collapse::FirstMisfit);
    assert_eq!(folded.levels, vec![Level::Compact, Level::Compact, Level::Compact]);
    assert!((folded.used - 120.0).abs() < 0.01, "{folded:?}");
    assert!(!folded.overflow, "the folded row fits: {folded:?}");
    // The edge room comes off the budget: a row that only fits flush does not fit here.
    let flush = fit::plan(&groups, 320.0, 0.0, fit::Collapse::FirstMisfit);
    let edged = fit::plan(&groups, 320.0, 40.0, fit::Collapse::FirstMisfit);
    assert_eq!(flush.levels, vec![Level::Natural, Level::Natural, Level::Natural]);
    assert_eq!(edged.levels, vec![Level::Natural, Level::Natural, Level::Compact]);
}

#[test]
fn groups_fold_before_the_row_overflows() {
    let groups = [g(300.0, 40.0), g(300.0, 40.0), g(300.0, 40.0)];
    let plan = fit::plan(&groups, 400.0, 0.0, fit::Collapse::FirstMisfit);
    assert_eq!(plan.levels, vec![Level::Natural, Level::Compact, Level::Compact]);
    assert!(!plan.overflow, "the folded row fits: {plan:?}");
    assert!(plan.used <= 400.0, "{plan:?}");
    // Too narrow even with every group folded: say so instead of drawing past the card.
    let tight = fit::plan(&groups, 100.0, 0.0, fit::Collapse::FirstMisfit);
    assert!(tight.overflow, "{tight:?}");
    assert!(tight.used > 100.0);
}

#[test]
fn folding_from_the_end_keeps_the_groups_before_it() {
    let groups = [g(100.0, 40.0), g(100.0, 40.0), g(100.0, 40.0)];
    let one = fit::plan(&groups, 260.0, 0.0, fit::Collapse::FromEnd);
    assert_eq!(one.levels, vec![Level::Natural, Level::Natural, Level::Compact]);
    let two = fit::plan(&groups, 180.0, 0.0, fit::Collapse::FromEnd);
    assert_eq!(two.levels, vec![Level::Natural, Level::Compact, Level::Compact]);
    // A group whose folded form is not narrower is left alone: folding it could never shorten the
    // row, so the groups to its left fold instead.
    let odd = [g(100.0, 40.0), g(40.0, 80.0)];
    let plan = fit::plan(&odd, 120.0, 0.0, fit::Collapse::FromEnd);
    assert_eq!(plan.levels, vec![Level::Compact, Level::Natural]);
}

#[test]
fn a_measured_stacked_form_is_kept_where_the_caller_prefers_it() {
    let groups = [fit::Group::measured(300.0, Some(200.0), 60.0), fit::Group::measured(300.0, Some(200.0), 60.0)];
    let preferred = [Level::Stacked, Level::Stacked];
    let roomy = fit::plan_preferred(&groups, 420.0, 0.0, &preferred, fit::Collapse::FromEnd);
    assert_eq!(roomy.levels, vec![Level::Stacked, Level::Stacked]);
    assert!(!roomy.overflow);
    let tight = fit::plan_preferred(&groups, 380.0, 0.0, &preferred, fit::Collapse::FromEnd);
    assert_eq!(tight.levels, vec![Level::Stacked, Level::Compact]);
    // A preferred level the group was never measured at keeps its widest measured form.
    let unmeasured_stack = [fit::Group::measured(300.0, None, 60.0)];
    let plan = fit::plan_preferred(&unmeasured_stack, 400.0, 0.0, &[Level::Stacked], fit::Collapse::FromEnd);
    assert_eq!(plan.levels, vec![Level::Natural]);
    // The chosen collapse order still applies when preferred levels are named: with the widest
    // forms as preferred, first-misfit plans the same row as `plan`, and differently from end-first.
    let row = [fit::Group::measured(100.0, None, 20.0), fit::Group::measured(150.0, None, 150.0), fit::Group::measured(60.0, None, 20.0)];
    let widest = [Level::Natural, Level::Natural, Level::Natural];
    let first = fit::plan_preferred(&row, 200.0, 0.0, &widest, fit::Collapse::FirstMisfit);
    assert_eq!(first.levels, fit::plan(&row, 200.0, 0.0, fit::Collapse::FirstMisfit).levels);
    // First-misfit folds group 0 and keeps group 1's form: its compact width (150) is not narrower
    // than its natural width (150), so folding it could never help the row.
    assert_eq!(first.levels, vec![Level::Compact, Level::Natural, Level::Compact], "{first:?}");
    assert!((first.used - 190.0).abs() < 0.01, "{first:?}");
    assert!(!first.overflow, "{first:?}");
    // From-the-end also keeps the preferred levels where compact is not narrower.
    let end = fit::plan_preferred(&row, 200.0, 0.0, &widest, fit::Collapse::FromEnd);
    assert_eq!(end.levels, vec![Level::Compact, Level::Natural, Level::Compact], "{end:?}");
    // A group whose compact form is wider than its preferred form is not folded to it: keeping the
    // second group stacked fits, folding it to compact does not.
    let uneven = [fit::Group::measured(300.0, Some(100.0), 60.0), fit::Group::measured(300.0, Some(100.0), 110.0)];
    let stacked = [Level::Stacked, Level::Stacked];
    let plan = fit::plan_preferred(&uneven, 165.0, 0.0, &stacked, fit::Collapse::FirstMisfit);
    assert_eq!(plan.levels, vec![Level::Compact, Level::Stacked], "{plan:?}");
    assert!((plan.used - 160.0).abs() < 0.01, "{plan:?}");
    assert!(!plan.overflow, "{plan:?}");
}

#[test]
fn an_unmeasured_group_takes_no_room_and_hostile_widths_do_not_panic() {
    let groups = [fit::Group::unmeasured(), g(100.0, 40.0)];
    let plan = fit::plan(&groups, 120.0, 0.0, fit::Collapse::FirstMisfit);
    assert_eq!(plan.levels, vec![Level::Natural, Level::Natural]);
    assert!((plan.used - 100.0).abs() < 0.01, "{plan:?}");
    let hostile = [fit::Group::natural(f32::NAN), fit::Group::measured(f32::INFINITY, Some(-1.0), f32::NAN)];
    for plan in [
        fit::plan(&hostile, f32::NAN, f32::INFINITY, fit::Collapse::FromEnd),
        fit::plan(&hostile, -500.0, 0.0, fit::Collapse::FirstMisfit),
        fit::plan_preferred(&hostile, f32::NAN, f32::NAN, &[Level::Compact; 9], fit::Collapse::FromEnd),
    ] {
        assert_eq!(plan.levels.len(), 2);
        assert!(plan.used.is_finite(), "{plan:?}");
    }
    // A tab past the plan's bound is planned to it and reported as overflowing.
    let many = vec![fit::Group::unmeasured(); fit::MAX_GROUPS + 1];
    let plan = fit::plan(&many, 1000.0, 0.0, fit::Collapse::FirstMisfit);
    assert_eq!(plan.levels.len(), fit::MAX_GROUPS);
    assert!(plan.overflow);
}

#[test]
fn a_1024_by_768_card_plans_its_groups_without_clipping() {
    // Five groups in the widths an app measures on its first frame.
    let groups = [g(150.0, 70.0), g(300.0, 100.0), g(260.0, 95.0), g(200.0, 90.0), g(120.0, 65.0)];
    let avail = 1024.0 - PAD_X * 2.0;
    let plan = fit::plan(&groups, avail, 0.0, fit::Collapse::FirstMisfit);
    assert!(!plan.overflow, "{plan:?}");
    assert!(plan.used + PAD_X * 2.0 <= 1024.0, "{plan:?}");
    assert_eq!(plan.level(0), Level::Natural);
    assert_eq!(plan.level(plan.levels.len().saturating_sub(1)), Level::Compact);
    // The three bands stay far inside a 768 pt window.
    let style = RibbonStyle::from_visuals(&egui::Visuals::light());
    let bands = Ribbon::new(&style).bands();
    assert!(bands.card() < 768.0);
    assert!(bands.total() >= bands.card());
}

#[test]
fn the_three_bands_stack_and_the_label_band_sits_under_the_commands() {
    let bands = Bands::office(24.0, 66.0);
    assert_eq!(bands.labels, fit::LABEL_BAND);
    assert!((bands.card() - (66.0 + fit::LABEL_BAND)).abs() < 0.01);
    assert!((bands.total() - (24.0 + bands.card())).abs() < 0.01);
    let card = Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, bands.card()));
    let commands = bands.command_band(card);
    let labels = bands.label_band(card);
    assert!((commands.bottom() - labels.top()).abs() < 0.01, "{commands:?} {labels:?}");
    assert!((labels.height() - fit::LABEL_BAND).abs() < 0.01);
    assert!(card.contains_rect(commands) && card.contains_rect(labels));
    // Captions off means no label band in the card at all.
    assert_eq!(Ribbon::new(&RibbonStyle::from_visuals(&egui::Visuals::light())).captions(false).bands().labels, 0.0);
}

#[test]
fn a_caption_never_reaches_into_its_launcher() {
    let band = Rect::from_min_size(egui::Pos2::ZERO, vec2(120.0, fit::LABEL_BAND));
    let (text, launcher) = fit::caption_slots(band, LAUNCHER_W);
    assert!(launcher.is_some(), "a launcher was asked for");
    if let Some(launcher) = launcher {
        assert!(text.right() <= launcher.left(), "{text:?} {launcher:?}");
        assert!(band.contains_rect(text) && band.left() <= launcher.left() && launcher.right() <= band.right());
        assert!(launcher.height() <= fit::LAUNCHER_BOX);
    }
    assert!((text.height() - band.height()).abs() < 0.01);
    // A band lower than the launcher box keeps the square inside the band.
    let low = Rect::from_min_size(egui::Pos2::ZERO, vec2(120.0, 8.0));
    let (_, low_launcher) = fit::caption_slots(low, LAUNCHER_W);
    let low_launcher = low_launcher.expect("room was asked for");
    assert!(low_launcher.height() <= 8.0 + 0.01, "{low_launcher:?}");
    assert!(low.contains_rect(low_launcher), "{low_launcher:?}");
    // No launcher, no reserved room; a hostile room reserves nothing either.
    assert_eq!(fit::caption_slots(band, 0.0), (band, None));
    assert_eq!(fit::caption_slots(band, f32::NEG_INFINITY), (band, None));
    assert!(fit::caption_slots(band, f32::NAN).1.is_none());
}

/// The caption is clipped to the room its launcher left: a caption wider than that slot never
/// paints over the launcher square.
#[test]
fn a_caption_is_clipped_to_the_room_left_by_its_launcher() {
    let ctx = egui::Context::default();
    let s = RibbonStyle::from_visuals(&egui::Visuals::light());
    let band = Rect::from_min_size(egui::Pos2::ZERO, vec2(80.0, fit::LABEL_BAND));
    let caption = "A group caption far wider than the band";
    let mut full = ctx.run_ui(egui::RawInput::default(), |ui| {
        caption_row(ui, &s, band, caption, Some("Dialog"), egui::Id::unique("launcher"));
    });
    full.textures_delta.clear();
    let (text_area, launcher) = fit::caption_slots(band, LAUNCHER_W);
    let launcher = launcher.expect("a launcher has its room");
    let clip = full
        .shapes
        .iter()
        .find_map(|cs| match &cs.shape {
            egui::Shape::Text(t) if t.galley.text() == caption => Some(cs.clip_rect),
            _ => None,
        })
        .expect("the caption is painted");
    assert!(clip.right() <= launcher.left() + 0.01, "the caption's clip {clip:?} stays left of the launcher {launcher:?}");
    assert!(clip.right() <= text_area.right() + 0.01, "and inside the text area {text_area:?}");
}

#[test]
fn a_group_is_at_least_as_wide_as_its_caption_and_its_launcher() {
    // The content is wider than the caption: the caption does not shrink it.
    assert!((fit::group_width(200.0, 60.0, LAUNCHER_W, GROUP_PAD) - (200.0 + GROUP_PAD * 2.0)).abs() < 0.01);
    // The caption and launcher are wider: the group grows to hold them with the same padding.
    let narrow = fit::group_width(40.0, 60.0, LAUNCHER_W, GROUP_PAD);
    assert!((narrow - (60.0 + LAUNCHER_W + GROUP_PAD * 2.0)).abs() < 0.01, "{narrow}");
    // A folded button is never narrower than its floor and holds its name.
    assert!(fit::compact_width(80.0, 0.0, CHEVRON, COMPACT_PAD, COMPACT_MIN) >= 80.0 + CHEVRON + COMPACT_PAD);
    assert_eq!(fit::compact_width(0.0, 0.0, 0.0, 0.0, COMPACT_MIN), COMPACT_MIN);
    assert!(fit::group_width(f32::NAN, -5.0, f32::INFINITY, GROUP_PAD).is_finite());
}

/// The caller's preferred levels are drawn when they fit: two measured stacked forms that fit the
/// row keep it, instead of the row starting from the widest forms and folding from the end.
#[test]
fn a_callers_preferred_levels_are_planned() {
    let ctx = egui::Context::default();
    let style = RibbonStyle::from_visuals(&egui::Visuals::light());
    let groups = [fit::Group::measured(300.0, Some(200.0), 60.0), fit::Group::measured(300.0, Some(200.0), 60.0)];
    let mut seen = Vec::new();
    let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(420.0, 200.0))), ..Default::default() };
    let mut full = ctx.run_ui(input, |ui| {
        Ribbon::new(&style).frame(RibbonFrame::Flush).captions(true).groups(&groups).preferred(&[fit::Level::Stacked, fit::Level::Stacked]).show(
            ui,
            |ui| {
                for caption in ["Clipboard", "Font"] {
                    let r = RibbonGroup::new(caption, &style).show(ui, |ui| {
                        ui.allocate_exact_size(vec2(40.0, 20.0), Sense::hover());
                    });
                    seen.push(r.level);
                }
            },
        );
    });
    full.textures_delta.clear();
    assert_eq!(seen, vec![fit::Level::Stacked, fit::Level::Stacked], "the preferred levels are kept when they fit");
}

#[test]
fn a_narrow_card_folds_the_groups_that_do_not_fit() {
    let ctx = egui::Context::default();
    let groups = [g(200.0, 60.0), g(200.0, 60.0), g(200.0, 60.0)];
    let (outer, seen) = planned_row(&ctx, 400.0, Some(&groups));
    assert_eq!(seen.len(), 3);
    assert_eq!(seen[0].0, Level::Natural, "{seen:?}");
    assert_eq!(seen[1].0, Level::Compact, "{seen:?}");
    assert_eq!(seen[2].0, Level::Compact, "{seen:?}");
    // A folded group is narrower than the rows it replaces and the row stays inside the card.
    assert!(seen[2].1 < 200.0, "{seen:?}");
    let drawn: f32 = seen.iter().map(|(_, width)| *width).sum();
    assert!(drawn <= outer.width(), "{drawn} in {}", outer.width());
}

fn click(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }
}

/// A folded group's popup fits a window narrower than its content: it has no fixed minimum width,
/// reserves its frame out of the window, and its scroll viewport has no 64-point floor, so a wide
/// group can still scroll to its trailing edge.
#[test]
fn a_folded_popup_fits_a_narrow_window_and_scrolls_wide_content() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let style = RibbonStyle::from_visuals(&egui::Visuals::light());
    let group_id = egui::Id::unique("narrow_folded_group");
    let popup_id = group_id.with("folded").with("popup");
    let window = Rect::from_min_size(egui::Pos2::ZERO, vec2(60.0, 200.0));
    let frame = |events: Vec<egui::Event>| {
        let input = egui::RawInput { screen_rect: Some(window), events, ..Default::default() };
        let mut full = ctx.run_ui(input, |ui| {
            RibbonGroup::new("Font", &style).show_folded(
                ui,
                |ui| {
                    ui.allocate_exact_size(vec2(300.0, 20.0), Sense::hover());
                },
                group_id,
            );
        });
        full.textures_delta.clear();
        full
    };
    frame(vec![]);
    let full = frame(vec![]);
    let button = full
        .platform_output
        .accesskit_update
        .as_ref()
        .and_then(|u| {
            u.nodes.iter().find(|(_, n)| n.label() == Some("Font") && n.role() == egui::accesskit::Role::Button).and_then(|(_, n)| n.bounds())
        })
        .expect("the folded button");
    let pos = egui::pos2(((button.x0 + button.x1) / 2.0) as f32, ((button.y0 + button.y1) / 2.0) as f32);
    frame(vec![egui::Event::PointerMoved(pos), click(pos, true)]);
    frame(vec![click(pos, false)]);
    let mut widest = 0.0_f32;
    for _ in 0..4 {
        frame(vec![]);
        if let Some(rect) = ctx.memory(|m| m.area_rect(popup_id)) {
            widest = widest.max(rect.width());
        }
    }
    assert!(widest > 0.0, "the folded popup is open");
    assert!(widest <= window.width() - 16.0 + 0.5, "the popup keeps the window's 16-point margin: {widest}");
}

/// Folding a group into its popup keeps the content's id scope: a FontBox with an uncommitted
/// size edit shows that pending text in the popup, not the bound size.
#[test]
fn a_folded_popup_keeps_the_groups_content_ids() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let style = RibbonStyle::from_visuals(&egui::Visuals::light());
    let font_style = FontBoxStyle::from_visuals(&egui::Visuals::light());
    let group_id = egui::Id::unique("folded_content_id");
    let families = vec!["Inter".to_string()];
    let labels = FontBoxLabels { font: "Font", size: "Size", grow: "Grow", shrink: "Shrink", clear: "Clear" };
    let (mut family, mut size) = ("Inter".to_string(), Some(11.0));
    let mut frame = |events: Vec<egui::Event>, rows: bool| {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(500.0, 200.0))), events, ..Default::default() };
        let mut full = ctx.run_ui(input, |ui| {
            let group = RibbonGroup::new("Font", &style);
            let add = |ui: &mut egui::Ui| {
                FontBox::new(&mut family, &mut size, &families, &font_style, labels).show(ui);
            };
            if rows {
                group.show_rows(ui, add, Level::Natural, group_id);
            } else {
                group.show_folded(ui, add, group_id);
            }
        });
        full.textures_delta.clear();
        full
    };
    let centre = |full: &egui::FullOutput, label: &str, role: egui::accesskit::Role| {
        let b = full
            .platform_output
            .accesskit_update
            .as_ref()
            .and_then(|u| u.nodes.iter().find(|(_, n)| n.label() == Some(label) && n.role() == role).and_then(|(_, n)| n.bounds()))
            .expect("the node has bounds");
        egui::pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32)
    };
    let has_value = |full: &egui::FullOutput, value: &str| {
        full.platform_output.accesskit_update.as_ref().is_some_and(|u| u.nodes.iter().any(|(_, n)| n.value() == Some(value)))
    };
    // Open and close the folded popup once: its first open is egui's invisible sizing pass, which
    // disables the content. With its area remembered, the next open draws the content live.
    let full = frame(vec![], false);
    let button = centre(&full, "Font", egui::accesskit::Role::Button);
    frame(vec![egui::Event::PointerMoved(button), click(button, true)], false);
    frame(vec![click(button, false)], false);
    for _ in 0..2 {
        frame(vec![], false);
    }
    frame(vec![egui::Event::PointerMoved(button), click(button, true)], false);
    frame(vec![click(button, false)], false);
    // Type a pending size into the group's rows.
    frame(vec![], true);
    let full = frame(vec![], true);
    let chevron = centre(&full, "Size", egui::accesskit::Role::ComboBox);
    let field = egui::pos2(chevron.x - 20.0, chevron.y);
    frame(vec![egui::Event::PointerMoved(field), click(field, true)], true);
    frame(vec![click(field, false)], true);
    frame(vec![egui::Event::Text("4".into())], true);
    let full = frame(vec![], true);
    assert!(has_value(&full, "114"), "the rows show the pending size");
    // Fold the group and open its popup: the FontBox keeps its pending buffer through its id.
    frame(vec![], false);
    let full = frame(vec![], false);
    let button = centre(&full, "Font", egui::accesskit::Role::Button);
    frame(vec![egui::Event::PointerMoved(button), click(button, true)], false);
    frame(vec![click(button, false)], false);
    let mut pending_in_popup = false;
    for _ in 0..4 {
        let full = frame(vec![], false);
        pending_in_popup |= has_value(&full, "114");
    }
    assert!(pending_in_popup, "the popup's FontBox shows the pending size 114, not the bound 11");
}

/// A folded popup dismisses on an outside click while clicks inside it keep it open.
#[test]
fn a_folded_popup_dismisses_on_outside_click_and_keeps_inside_clicks() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let style = RibbonStyle::from_visuals(&egui::Visuals::light());
    let group_id = egui::Id::unique("outside_close_group");
    let frame = |events: Vec<egui::Event>| {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 200.0))), events, ..Default::default() };
        let mut full = ctx.run_ui(input, |ui| {
            RibbonGroup::new("Font", &style).show_folded(
                ui,
                |ui| {
                    ui.add(egui::Button::new("Inside"));
                },
                group_id,
            );
        });
        full.textures_delta.clear();
        full
    };
    let centre = |full: &egui::FullOutput, label: &str| {
        let b = full
            .platform_output
            .accesskit_update
            .as_ref()
            .and_then(|u| u.nodes.iter().find(|(_, n)| n.label() == Some(label)).and_then(|(_, n)| n.bounds()))
            .expect("node with bounds");
        egui::pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32)
    };
    let listed = |full: &egui::FullOutput, label: &str| {
        full.platform_output.accesskit_update.as_ref().is_some_and(|u| u.nodes.iter().any(|(_, n)| n.label() == Some(label)))
    };
    let full = frame(vec![]);
    let trigger = centre(&full, "Font");
    frame(vec![egui::Event::PointerMoved(trigger), click(trigger, true)]);
    frame(vec![click(trigger, false)]);
    let full = frame(vec![]);
    assert!(listed(&full, "Inside"), "the folded popup is open");
    let inside = centre(&full, "Inside");
    frame(vec![egui::Event::PointerMoved(inside), click(inside, true)]);
    frame(vec![click(inside, false)]);
    let full = frame(vec![]);
    assert!(listed(&full, "Inside"), "clicking inside the popup keeps it open");
    let outside = egui::pos2(700.0, 150.0);
    frame(vec![egui::Event::PointerMoved(outside), click(outside, true)]);
    frame(vec![click(outside, false)]);
    let full = frame(vec![]);
    assert!(!listed(&full, "Inside"), "clicking outside dismisses the popup");
}

/// A fully clipped ribbon control is inert outside a scroll area, and stays enabled in one.
#[test]
fn clipped_ribbon_controls_are_inert_outside_scroll_areas() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let style = RibbonStyle::from_visuals(&egui::Visuals::light());
    let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 100.0));
    let run = |clip: Rect, events: Vec<egui::Event>| -> (egui::FullOutput, egui::Id, bool) {
        let input = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
        let mut id = egui::Id::NULL;
        let mut clicked = false;
        let mut full = ctx.run_ui(input, |ui| {
            ui.set_clip_rect(clip);
            let r = toggle(ui, &style, false, "Bold", |_, _, _| {});
            id = r.id;
            clicked = r.clicked();
        });
        full.textures_delta.clear();
        (full, id, clicked)
    };
    let (_, target, _) = run(screen, vec![]);
    ctx.memory_mut(|m| m.request_focus(target));
    run(screen, vec![]);
    assert_eq!(ctx.memory(|m| m.focused()), Some(target), "the toggle has focus before clipping");
    let away = Rect::from_min_size(egui::pos2(300.0, 0.0), vec2(100.0, 100.0));
    let (full, _, _) = run(away, vec![]);
    assert_ne!(ctx.memory(|m| m.focused()), Some(target), "the clipped toggle drops focus");
    let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    let node = update.nodes.iter().map(|(_, n)| n).find(|n| n.label() == Some("Bold")).expect("the toggle node");
    assert!(node.is_disabled(), "the clipped toggle reads as disabled");
    let enter = egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    let (_, _, clicked) = run(away, vec![enter]);
    assert!(!clicked, "the clipped toggle cannot take Enter");
    // A control scrolled out along a scrollable (horizontal) axis stays enabled for keyboard
    // access, and focusing it scrolls it into view.
    let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
    let mut out = ctx.run_ui(input, |ui| {
        egui::ScrollArea::horizontal().max_width(40.0).min_scrolled_width(0.0).show(ui, |ui| {
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Min), |ui| {
                ui.add_space(100.0);
                toggle(ui, &style, false, "Italic", |_, _, _| {});
            });
        });
    });
    out.textures_delta.clear();
    let update = out.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    let node = update.nodes.iter().map(|(_, n)| n).find(|n| n.label() == Some("Italic")).expect("the scrolled toggle node");
    assert!(!node.is_disabled(), "a horizontally scrolled-out ribbon control stays enabled inside a scroll area");
}

/// A control fully clipped on a fixed axis (horizontally inside a vertical-only scroll area)
/// stays inert: scrolling cannot reveal it.
#[test]
fn a_horizontally_clipped_control_in_a_vertical_scroll_area_is_inert() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let style = RibbonStyle::from_visuals(&egui::Visuals::light());
    let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(100.0, 100.0));
    let frame = |events: Vec<egui::Event>| -> (egui::FullOutput, egui::Id, bool) {
        let input = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
        let mut id = egui::Id::NULL;
        let mut clicked = false;
        let mut full = ctx.run_ui(input, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.add_space(200.0);
                    let r = toggle(ui, &style, false, "Italic", |_, _, _| {});
                    id = r.id;
                    clicked = r.clicked();
                });
            });
        });
        full.textures_delta.clear();
        (full, id, clicked)
    };
    let (full, target, _) = frame(vec![]);
    let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    let node = update.nodes.iter().map(|(_, n)| n).find(|n| n.label() == Some("Italic")).expect("the toggle node");
    assert!(node.is_disabled(), "a horizontally clipped control in a vertical scroll area is inert");
    let tab = egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    for _ in 0..4 {
        frame(vec![tab.clone()]);
    }
    assert_ne!(ctx.memory(|m| m.focused()), Some(target), "Tab skips the unreachable control");
    let enter = egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    let (_, _, clicked) = frame(vec![enter]);
    assert!(!clicked, "Enter cannot activate the unreachable control");
}

/// A zero-width or zero-height clip crossing a control makes it inert.
#[test]
fn an_empty_clip_makes_ribbon_controls_inert() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let style = RibbonStyle::from_visuals(&egui::Visuals::light());
    let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(100.0, 100.0));
    let run = |clip: Rect| -> (egui::FullOutput, bool) {
        let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
        let mut clicked = false;
        let mut full = ctx.run_ui(input, |ui| {
            ui.set_clip_rect(clip);
            clicked = toggle(ui, &style, false, "Bold", |_, _, _| {}).clicked();
        });
        full.textures_delta.clear();
        (full, clicked)
    };
    for clip in [Rect::from_min_size(egui::pos2(0.0, 12.0), vec2(100.0, 0.0)), Rect::from_min_size(egui::pos2(12.0, 0.0), vec2(0.0, 100.0))] {
        let (full, clicked) = run(clip);
        let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
        let node = update.nodes.iter().map(|(_, n)| n).find(|n| n.label() == Some("Bold")).expect("the toggle node");
        assert!(node.is_disabled(), "an empty clip makes the control inert: {clip:?}");
        assert!(!clicked, "an empty clip cannot be clicked");
    }
    let (full, _) = run(screen);
    let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    let node = update.nodes.iter().map(|(_, n)| n).find(|n| n.label() == Some("Bold")).expect("the toggle node");
    assert!(!node.is_disabled(), "a positive-area clip keeps the control reachable");
}

/// A caller-owned full-size horizontal scroll area still reveals controls scrolled out along
/// its enabled axis.
#[test]
fn a_full_size_horizontal_scroll_area_keeps_scrolled_out_controls_reachable() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let style = RibbonStyle::from_visuals(&egui::Visuals::light());
    let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(100.0, 100.0));
    let frame = || -> egui::FullOutput {
        let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
        let mut full = ctx.run_ui(input, |ui| {
            egui::ScrollArea::horizontal().show(ui, |ui| {
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Min), |ui| {
                    ui.add_space(200.0);
                    toggle(ui, &style, false, "Italic", |_, _, _| {});
                });
            });
        });
        full.textures_delta.clear();
        full
    };
    let _ = frame();
    let full = frame();
    let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    let node = update.nodes.iter().map(|(_, n)| n).find(|n| n.label() == Some("Italic")).expect("the toggle node");
    assert!(!node.is_disabled(), "a full-size horizontal scroll area keeps its scrolled-out control reachable");
}

/// A caller-owned full-height vertical scroll area still reveals controls scrolled out along
/// its enabled axis.
#[test]
fn a_full_height_vertical_scroll_area_keeps_scrolled_out_controls_reachable() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let style = RibbonStyle::from_visuals(&egui::Visuals::light());
    let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(100.0, 100.0));
    let frame = || -> egui::FullOutput {
        let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
        let mut full = ctx.run_ui(input, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.add_space(200.0);
                    toggle(ui, &style, false, "Italic", |_, _, _| {});
                });
            });
        });
        full.textures_delta.clear();
        full
    };
    let _ = frame();
    let full = frame();
    let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    let node = update.nodes.iter().map(|(_, n)| n).find(|n| n.label() == Some("Italic")).expect("the toggle node");
    assert!(!node.is_disabled(), "a full-height vertical scroll area keeps its scrolled-out control reachable");
}

/// A solid scrollbar in an overflowing ribbon row does not consume the caption band's height.
#[test]
fn an_overflowing_row_keeps_the_caption_band_with_solid_scroll_bars() {
    let ctx = egui::Context::default();
    ctx.all_styles_mut(|style| style.spacing.scroll = egui::style::ScrollStyle::solid());
    let style = RibbonStyle::from_visuals(&egui::Visuals::light());
    let groups = [g(300.0, 300.0)];
    let mut clip = Rect::NOTHING;
    for _ in 0..12 {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(100.0, 200.0))), ..Default::default() };
        let mut full = ctx.run_ui(input, |ui| {
            Ribbon::new(&style).frame(RibbonFrame::Flush).captions(true).groups(&groups).show(ui, |ui| {
                RibbonGroup::new("Font", &style).show(ui, |ui| {
                    clip = ui.clip_rect();
                    // Advance the cursor rather than allocating one wide widget: the horizontal
                    // layout clamps a single oversized widget to the available width, while
                    // `add_space` really widens the group's content so the row overflows.
                    ui.add_space(290.0);
                    ui.allocate_exact_size(vec2(20.0, 20.0), Sense::hover());
                });
            });
        });
        full.textures_delta.clear();
    }
    let needed = style.content_height + style.label_band;
    assert!(clip.height() + 0.5 >= needed, "a solid scroll bar must not clip the caption band: {} < {needed}", clip.height());
}

/// Disabling the ribbon disables the contents of an already-open folded popup.
#[test]
fn disabling_the_ribbon_disables_an_open_folded_popup() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let style = RibbonStyle::from_visuals(&egui::Visuals::light());
    let group_id = egui::Id::unique("disabled_popup_group");
    let frame = |enabled: bool, events: Vec<egui::Event>| {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 200.0))), events, ..Default::default() };
        let mut full = ctx.run_ui(input, |ui| {
            ui.add_enabled_ui(enabled, |ui| {
                RibbonGroup::new("Font", &style).show_folded(
                    ui,
                    |ui| {
                        ui.add(egui::Button::new("Inside"));
                    },
                    group_id,
                );
            });
        });
        full.textures_delta.clear();
        full
    };
    let full = frame(true, vec![]);
    let trigger = full
        .platform_output
        .accesskit_update
        .as_ref()
        .and_then(|u| u.nodes.iter().find(|(_, n)| n.label() == Some("Font")).and_then(|(_, n)| n.bounds()))
        .map(|b| egui::pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32))
        .expect("folded trigger");
    frame(true, vec![egui::Event::PointerMoved(trigger), click(trigger, true)]);
    frame(true, vec![click(trigger, false)]);
    let full = frame(true, vec![]);
    let node = |full: &egui::FullOutput| {
        full.platform_output
            .accesskit_update
            .as_ref()
            .and_then(|u| u.nodes.iter().map(|(_, n)| n).find(|n| n.label() == Some("Inside")))
            .map(|n| n.is_disabled())
    };
    assert_eq!(node(&full), Some(false), "the popup content starts enabled");
    let full = frame(false, vec![]);
    assert_eq!(node(&full), Some(true), "disabling the ribbon disables the open popup content");
}

/// A keyboard-focused ribbon control draws a focus ring, even over its selected outline.
#[test]
fn a_focused_ribbon_control_shows_its_focus_ring() {
    let ctx = egui::Context::default();
    let style = RibbonStyle::from_visuals(&egui::Visuals::light());
    let run = || {
        let mut id = None;
        let mut full = ctx.run_ui(egui::RawInput::default(), |ui| {
            id = Some(toggle(ui, &style, true, "Bold", |_, _, _| {}).id);
        });
        full.textures_delta.clear();
        (full, id.expect("the toggle is laid out"))
    };
    let (_, target) = run();
    ctx.memory_mut(|m| m.request_focus(target));
    let (full, _) = run();
    let ring =
        full.shapes.iter().any(|cs| matches!(&cs.shape, egui::Shape::Rect(r) if r.stroke.width == 1.5 && r.stroke.color == style.selected_stroke));
    assert!(ring, "the focused toggle shows a focus ring");
}

/// A ribbon control scrolled out of its row is revealed when keyboard focus reaches it.
#[test]
fn a_scrolled_out_ribbon_control_is_revealed_on_keyboard_focus() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let style = RibbonStyle::from_visuals(&egui::Visuals::light());
    let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(200.0, 100.0));
    let frame = |events: Vec<egui::Event>| -> (egui::Id, Rect, Rect) {
        let input = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
        let (mut target, mut control, mut viewport) = (egui::Id::NULL, Rect::NOTHING, Rect::NOTHING);
        let mut full = ctx.run_ui(input, |ui| {
            egui::ScrollArea::horizontal().max_width(40.0).min_scrolled_width(0.0).animated(false).show(ui, |ui| {
                ui.with_layout(Layout::left_to_right(Align::Min), |ui| {
                    ui.add_space(100.0);
                    let r = toggle(ui, &style, false, "Italic", |_, _, _| {});
                    target = r.id;
                    control = r.rect;
                    viewport = ui.clip_rect();
                });
            });
        });
        full.textures_delta.clear();
        (target, control, viewport)
    };
    let (target, mut control, mut viewport) = frame(vec![]);
    assert!(control.left() >= viewport.right(), "the control starts scrolled out: {control:?} vs {viewport:?}");
    let tab = egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    frame(vec![tab]);
    assert_eq!(ctx.memory(|m| m.focused()), Some(target), "Tab reaches the scrolled-out control");
    for _ in 0..3 {
        let (_, c, v) = frame(vec![]);
        control = c;
        viewport = v;
    }
    let visible = viewport.intersect(control).width() >= control.width() - 0.5;
    assert!(visible, "focusing the scrolled-out control scrolls it into view: {control:?} vs {viewport:?}");
}

#[test]
fn a_ribbon_without_measurements_draws_every_group_in_its_rows() {
    let ctx = egui::Context::default();
    let (_, seen) = planned_row(&ctx, 120.0, None);
    assert_eq!(seen.len(), 3);
    assert!(seen.iter().all(|(level, _)| *level == Level::Natural), "{seen:?}");
}
