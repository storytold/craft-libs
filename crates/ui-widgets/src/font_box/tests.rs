use super::*;

#[test]
fn sizes_format_without_a_trailing_zero() {
    assert_eq!(format_size(11.0), "11");
    assert_eq!(format_size(10.5), "10.5");
    assert_eq!(format_size(11.04), "11", "one-decimal formatting that rounds to an integer drops the trailing .0");
    assert_eq!(format_size(11.34), "11.3");
}

#[test]
fn typed_sizes_round_to_half_points_and_clamp() {
    assert_eq!(parse_size("12"), Some(12.0));
    assert_eq!(parse_size("10,5"), Some(10.5));
    assert_eq!(parse_size(" 11.3 pt"), Some(11.5));
    assert_eq!(parse_size("0"), Some(MIN_SIZE));
    assert_eq!(parse_size("99999"), Some(MAX_SIZE));
    assert_eq!(parse_size("big"), None);
    assert_eq!(parse_size("NaN"), None);
}

#[test]
fn grow_and_shrink_walk_the_preset_list_then_single_points() {
    assert_eq!(step(Some(11.0), DEFAULT_SIZES, true), 12.0);
    assert_eq!(step(Some(11.0), DEFAULT_SIZES, false), 10.5);
    assert_eq!(step(Some(13.0), DEFAULT_SIZES, true), 14.0);
    assert_eq!(step(Some(72.0), DEFAULT_SIZES, true), 73.0);
    assert_eq!(step(Some(8.0), DEFAULT_SIZES, false), 7.0);
    assert_eq!(step(Some(1.0), DEFAULT_SIZES, false), MIN_SIZE);
    assert_eq!(step(None, DEFAULT_SIZES, true), 12.0, "a mixed size starts from 11");
}

/// The next preset is the nearest one in the asked-for direction, not the first one listed.
/// Custom presets closer than a hundredth of a point are still the next preset.
#[test]
fn grow_and_shrink_keep_nearby_custom_presets() {
    let sizes = [10.31, 10.315];
    assert_eq!(step(Some(10.31), &sizes, true), 10.315, "grow to the next preset even 0.005 above");
    assert_eq!(step(Some(10.315), &sizes, false), 10.31, "shrink to the next preset even 0.005 below");
}

#[test]
fn grow_and_shrink_pick_the_nearest_preset_whatever_the_order() {
    let sizes = [24.0, 18.0, 12.0];
    assert_eq!(step(Some(14.0), &sizes, true), 18.0, "the smallest preset above 14");
    assert_eq!(step(Some(20.0), &sizes, false), 18.0, "the largest preset below 20");
}

fn run(ctx: &egui::Context, family: &mut String, size: &mut Option<f32>, events: Vec<egui::Event>) -> (FontBoxResponse, egui::FullOutput) {
    let style = FontBoxStyle::from_visuals(&egui::Visuals::light());
    let families = vec!["Inter".to_string(), "Georgia".to_string(), "Menlo".to_string()];
    let labels =
        FontBoxLabels { font: "Font", size: "Font Size", grow: "Increase Font Size", shrink: "Decrease Font Size", clear: "Clear Formatting" };
    let mut out = FontBoxResponse::default();
    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(500.0, 400.0))), events, ..Default::default() };
    let mut full = ctx.run_ui(input, |ui| out = FontBox::new(family, size, &families, &style, labels).clear(true).show(ui));
    full.textures_delta.clear();
    (out, full)
}

/// The centre of the accessible node with this label.
fn centre(full: &egui::FullOutput, label: &str) -> egui::Pos2 {
    let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    let node = update.nodes.iter().map(|(_, n)| n).find(|n| n.label() == Some(label)).expect("node with the label");
    let b = node.bounds().expect("bounds");
    egui::pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32)
}

#[test]
fn grow_button_steps_the_size_and_reports_it() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let (mut family, mut size) = ("Inter".to_string(), Some(11.0));
    let (_, full) = run(&ctx, &mut family, &mut size, vec![]);
    let p = centre(&full, "Increase Font Size");
    run(&ctx, &mut family, &mut size, vec![egui::Event::PointerMoved(p), click(p, true)]);
    let (r, _) = run(&ctx, &mut family, &mut size, vec![click(p, false)]);
    assert!(r.size_changed);
    assert_eq!(size, Some(12.0));
}

/// Grow and shrink stop at Word's limits, so a click there leaves the size as it is: that is no
/// change, and the box says so.
#[test]
fn grow_and_shrink_at_the_limits_report_no_change() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let (mut family, mut size) = ("Inter".to_string(), Some(MAX_SIZE));
    let (_, full) = run(&ctx, &mut family, &mut size, vec![]);
    let grow = centre(&full, "Increase Font Size");
    run(&ctx, &mut family, &mut size, vec![egui::Event::PointerMoved(grow), click(grow, true)]);
    let (r, _) = run(&ctx, &mut family, &mut size, vec![click(grow, false)]);
    assert!(!r.size_changed, "grow at the limit changes nothing");
    assert_eq!(size, Some(MAX_SIZE), "the size stays where it is");

    let (mut family, mut size) = ("Inter".to_string(), Some(MIN_SIZE));
    let (_, full) = run(&ctx, &mut family, &mut size, vec![]);
    let shrink = centre(&full, "Decrease Font Size");
    run(&ctx, &mut family, &mut size, vec![egui::Event::PointerMoved(shrink), click(shrink, true)]);
    let (r, _) = run(&ctx, &mut family, &mut size, vec![click(shrink, false)]);
    assert!(!r.size_changed, "shrink at the limit changes nothing");
    assert_eq!(size, Some(MIN_SIZE), "the size stays where it is");
}

/// A picked preset keeps its own numeric value, even a size off the half-point grid that typed
/// text would round; only typed sizes round to the nearest half point.
#[test]
fn a_picked_size_preset_keeps_its_value() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let style = FontBoxStyle::from_visuals(&egui::Visuals::light());
    let families = vec!["Inter".to_string()];
    let labels =
        FontBoxLabels { font: "Font", size: "Font Size", grow: "Increase Font Size", shrink: "Decrease Font Size", clear: "Clear Formatting" };
    // A mixed selection shows the size field blank, so typing replaces it instead of appending.
    let (mut family, mut size) = ("Inter".to_string(), None);
    let sizes = [10.3_f32, 11.0, 12.0];
    let mut frame = |events: Vec<egui::Event>| {
        let input =
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(500.0, 400.0))), events, ..Default::default() };
        let mut out = FontBoxResponse::default();
        let mut full = ctx.run_ui(input, |ui| out = FontBox::new(&mut family, &mut size, &families, &style, labels).sizes(&sizes).show(ui));
        full.textures_delta.clear();
        (out, full)
    };
    let (_, full) = frame(vec![]);
    let chevron = centre(&full, "Font Size");
    let field = egui::pos2(chevron.x - 20.0, chevron.y);
    frame(vec![egui::Event::PointerMoved(field), click(field, true)]);
    frame(vec![click(field, false)]);
    frame(vec![egui::Event::Text("10.3".into())]);
    let (_, full) = frame(vec![]);
    let row = centre(&full, "10.3");
    frame(vec![egui::Event::PointerMoved(row), click(row, true)]);
    let (r, _) = frame(vec![click(row, false)]);
    assert!(r.size_changed, "the pick is a change");
    assert_eq!(size, Some(10.3), "the picked preset keeps its own value, not 10.5");
}

/// Two presets that format to the same text stay distinct: a pick returns the value of the row
/// that was clicked, not the first preset with the same display text.
#[test]
fn a_picked_size_preset_with_a_shared_display_keeps_its_own_value() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let style = FontBoxStyle::from_visuals(&egui::Visuals::light());
    let families = vec!["Inter".to_string()];
    let labels =
        FontBoxLabels { font: "Font", size: "Font Size", grow: "Increase Font Size", shrink: "Decrease Font Size", clear: "Clear Formatting" };
    let (mut family, mut size) = ("Inter".to_string(), None);
    let sizes = [10.31_f32, 10.34];
    let mut frame = |events: Vec<egui::Event>| {
        let input =
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(500.0, 400.0))), events, ..Default::default() };
        let mut out = FontBoxResponse::default();
        let mut full = ctx.run_ui(input, |ui| out = FontBox::new(&mut family, &mut size, &families, &style, labels).sizes(&sizes).show(ui));
        full.textures_delta.clear();
        (out, full)
    };
    let (_, full) = frame(vec![]);
    let chevron = centre(&full, "Font Size");
    let field = egui::pos2(chevron.x - 20.0, chevron.y);
    frame(vec![egui::Event::PointerMoved(field), click(field, true)]);
    frame(vec![click(field, false)]);
    frame(vec![egui::Event::Text("10.3".into())]);
    let (_, full) = frame(vec![]);
    // Both rows read "10.3"; pick the lower one (the second preset).
    let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    let mut rows: Vec<egui::Pos2> = update
        .nodes
        .iter()
        .filter(|(_, n)| n.label() == Some("10.3"))
        .filter_map(|(_, n)| n.bounds())
        .map(|b| egui::pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32))
        .collect();
    rows.sort_by(|a, b| a.y.partial_cmp(&b.y).unwrap_or(std::cmp::Ordering::Equal));
    let row = *rows.last().expect("two rows display 10.3");
    frame(vec![egui::Event::PointerMoved(row), click(row, true)]);
    let (r, _) = frame(vec![click(row, false)]);
    assert!(r.size_changed, "the pick is a change");
    assert_eq!(size, Some(10.34), "the clicked row's own value, not the first 10.3");
}

/// Rows are selected by the numeric size, not the formatted text: two presets that both read
/// "10.3" select only the matching one, and a size matching no preset selects none.
#[test]
fn size_rows_are_selected_by_numeric_identity() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let style = FontBoxStyle::from_visuals(&egui::Visuals::light());
    let families = vec!["Inter".to_string()];
    let labels =
        FontBoxLabels { font: "Font", size: "Font Size", grow: "Increase Font Size", shrink: "Decrease Font Size", clear: "Clear Formatting" };
    let sizes = [10.31_f32, 10.34];
    let (mut family, mut size) = ("Inter".to_string(), Some(10.34));
    let mut frame = |events: Vec<egui::Event>, size: &mut Option<f32>| {
        let input =
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(500.0, 400.0))), events, ..Default::default() };
        let mut out = FontBoxResponse::default();
        let mut full = ctx.run_ui(input, |ui| out = FontBox::new(&mut family, size, &families, &style, labels).sizes(&sizes).show(ui));
        full.textures_delta.clear();
        (out, full)
    };
    let (_, full) = frame(vec![], &mut size);
    let chevron = centre(&full, "Font Size");
    frame(vec![egui::Event::PointerMoved(chevron), click(chevron, true)], &mut size);
    frame(vec![click(chevron, false)], &mut size);
    let (_, full) = frame(vec![], &mut size);
    let rows = |full: &egui::FullOutput| -> Vec<bool> {
        let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
        let mut rows: Vec<(f32, bool)> = update
            .nodes
            .iter()
            .filter(|(_, n)| n.label() == Some("10.3"))
            .filter_map(|(_, n)| n.bounds().map(|b| (((b.y0 + b.y1) / 2.0) as f32, n.toggled() == Some(egui::accesskit::Toggled::True))))
            .collect();
        rows.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        rows.into_iter().map(|(_, selected)| selected).collect()
    };
    assert_eq!(rows(&full), vec![false, true], "only the 10.34 preset row is selected");
    size = Some(10.31);
    let (_, full) = frame(vec![], &mut size);
    assert_eq!(rows(&full), vec![true, false], "only the 10.31 preset row is selected");
    size = Some(10.32);
    let (_, full) = frame(vec![], &mut size);
    assert_eq!(rows(&full), vec![false, false], "a size matching no preset selects no row");
}

/// A keyboard user who opens the size list from the focused chevron and presses Escape gets the
/// list closed with focus back on that same chevron, not on the field or another widget, and
/// nothing committed.
#[test]
fn escape_closes_the_list_and_returns_focus_to_the_opener() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let style = FontBoxStyle::from_visuals(&egui::Visuals::light());
    let families = vec!["Inter".to_string(), "Georgia".to_string()];
    let labels =
        FontBoxLabels { font: "Font", size: "Font Size", grow: "Increase Font Size", shrink: "Decrease Font Size", clear: "Clear Formatting" };
    let (mut family, mut size) = ("Inter".to_string(), Some(11.0));
    let mut frame = |events: Vec<egui::Event>| {
        let input =
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(500.0, 400.0))), events, ..Default::default() };
        let mut out = FontBoxResponse::default();
        let mut full = ctx.run_ui(input, |ui| out = FontBox::new(&mut family, &mut size, &families, &style, labels).show(ui));
        full.textures_delta.clear();
        (out, full)
    };
    let listed = |full: &egui::FullOutput, label: &str| {
        full.platform_output.accesskit_update.as_ref().is_some_and(|u| u.nodes.iter().any(|(_, n)| n.label() == Some(label)))
    };
    // The size chevron's node: the ComboBox-labelled "Font Size" node, not the text field.
    let (_, full) = frame(vec![]);
    let chevron_node = full
        .platform_output
        .accesskit_update
        .as_ref()
        .and_then(|u| u.nodes.iter().find(|(_, n)| n.label() == Some("Font Size") && n.role() == egui::accesskit::Role::ComboBox).map(|(id, _)| *id))
        .expect("the size chevron is a node");
    // Tab until the chevron has keyboard focus.
    let mut opener = None;
    for _ in 0..8 {
        let tab = egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        frame(vec![tab]);
        frame(vec![]);
        if let Some(id) = ctx.memory(|m| m.focused())
            && id.accesskit_id() == chevron_node
        {
            opener = Some(id);
            break;
        }
    }
    let opener = opener.expect("Tab reaches the size chevron");
    // Enter on the focused chevron opens the size list.
    let enter = egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    frame(vec![enter]);
    let (_, full) = frame(vec![]);
    assert!(listed(&full, "10.5"), "the size list is open with its presets");
    // Escape closes it and gives the chevron its focus back.
    let esc = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    let (r, _) = frame(vec![esc]);
    assert!(!r.family_changed && !r.size_changed, "Escape commits nothing");
    let (_, full) = frame(vec![]);
    assert_eq!(ctx.memory(|m| m.focused()), Some(opener), "focus returns to the chevron that opened the list");
    assert!(!listed(&full, "10.5"), "the size list is closed");
    assert!(!listed(&full, "Georgia"), "no other list is open");
}

/// Escape from the size field while the family list is open cancels the size edit instead of
/// committing it because the family list consumed the key.
#[test]
fn escape_from_size_field_while_family_list_is_open_cancels_size_edit() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let style = FontBoxStyle::from_visuals(&egui::Visuals::light());
    let families = vec!["Inter".to_string(), "Georgia".to_string()];
    let labels =
        FontBoxLabels { font: "Font", size: "Font Size", grow: "Increase Font Size", shrink: "Decrease Font Size", clear: "Clear Formatting" };
    let (mut family, mut size) = ("Inter".to_string(), Some(11.0));
    let mut frame = |events: Vec<egui::Event>| {
        let input =
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(500.0, 400.0))), events, ..Default::default() };
        let mut out = FontBoxResponse::default();
        let mut full = ctx.run_ui(input, |ui| out = FontBox::new(&mut family, &mut size, &families, &style, labels).show(ui));
        full.textures_delta.clear();
        (out, full, size)
    };
    let listed = |full: &egui::FullOutput, label: &str| {
        full.platform_output.accesskit_update.as_ref().is_some_and(|u| u.nodes.iter().any(|(_, n)| n.label() == Some(label)))
    };
    let (_, full, _) = frame(vec![]);
    let family_chevron = full
        .platform_output
        .accesskit_update
        .as_ref()
        .and_then(|u| u.nodes.iter().find(|(_, n)| n.label() == Some("Font") && n.role() == egui::accesskit::Role::ComboBox).map(|(id, _)| *id))
        .expect("the family chevron");
    let tab = egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    let mut family_focused = false;
    for _ in 0..8 {
        frame(vec![tab.clone()]);
        frame(vec![]);
        if ctx.memory(|m| m.focused()).is_some_and(|id| id.accesskit_id() == family_chevron) {
            family_focused = true;
            break;
        }
    }
    assert!(family_focused, "Tab reaches the family chevron");
    let enter = egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    frame(vec![enter]);
    let (_, full, _) = frame(vec![]);
    assert!(listed(&full, "Georgia"), "the family list is open");
    let mut size_focused = false;
    for _ in 0..5 {
        frame(vec![tab.clone()]);
        let (_, full, _) = frame(vec![]);
        if let Some(focused) = ctx.memory(|m| m.focused())
            && full
                .platform_output
                .accesskit_update
                .as_ref()
                .is_some_and(|u| u.nodes.iter().any(|(id, n)| *id == focused.accesskit_id() && n.value() == Some("11")))
        {
            size_focused = true;
            break;
        }
    }
    assert!(size_focused, "Tab reaches the size field");
    frame(vec![egui::Event::Text("4".into())]);
    let esc = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    let (r, _, size_after) = frame(vec![esc]);
    assert!(!r.size_changed, "Escape cancels the size edit");
    assert_eq!(size_after, Some(11.0), "the bound size is unchanged");
    let (_, full, _) = frame(vec![]);
    assert!(!listed(&full, "Georgia"), "the family list is closed");
}

/// Keyboard focus rings the field when the chevron has focus, and rings a glyph button when the
/// keyboard lands on it: the focused control is visible before Enter is pressed.
#[test]
fn keyboard_focus_rings_the_chevron_field_and_glyph_buttons() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let style = FontBoxStyle::from_visuals(&egui::Visuals::light());
    let families = vec!["Inter".to_string()];
    let labels =
        FontBoxLabels { font: "Font", size: "Font Size", grow: "Increase Font Size", shrink: "Decrease Font Size", clear: "Clear Formatting" };
    let (mut family, mut size) = ("Inter".to_string(), Some(11.0));
    let mut frame = |events: Vec<egui::Event>| {
        let input =
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(500.0, 400.0))), events, ..Default::default() };
        let mut out = FontBoxResponse::default();
        let mut full = ctx.run_ui(input, |ui| out = FontBox::new(&mut family, &mut size, &families, &style, labels).clear(true).show(ui));
        full.textures_delta.clear();
        (out, full)
    };
    let focus_strokes = |full: &egui::FullOutput| {
        full.shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::Shape::Rect(r) if r.stroke.width == 1.5 && r.stroke.color == style.focus => Some(r.rect),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let node = |full: &egui::FullOutput, label: &str, role: egui::accesskit::Role| {
        full.platform_output
            .accesskit_update
            .as_ref()
            .and_then(|u| u.nodes.iter().find(|(_, n)| n.label() == Some(label) && n.role() == role).map(|(id, n)| (*id, n.bounds())))
    };
    let (_, full) = frame(vec![]);
    let (chevron, _) = node(&full, "Font Size", egui::accesskit::Role::ComboBox).expect("the size chevron");
    let (grow, grow_bounds) = node(&full, "Increase Font Size", egui::accesskit::Role::Button).expect("the grow button");
    let grow_bounds = grow_bounds.expect("the grow button has bounds");
    let tab = egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    let mut chevron_focused = false;
    for _ in 0..8 {
        frame(vec![tab.clone()]);
        let (_, full) = frame(vec![]);
        if ctx.memory(|m| m.focused()).is_some_and(|id| id.accesskit_id() == chevron) {
            assert!(!focus_strokes(&full).is_empty(), "the field shows the focus while its chevron has it");
            chevron_focused = true;
            break;
        }
    }
    assert!(chevron_focused, "Tab reaches the size chevron");
    let mut grow_focused = false;
    for _ in 0..4 {
        frame(vec![tab.clone()]);
        let (_, full) = frame(vec![]);
        if ctx.memory(|m| m.focused()).is_some_and(|id| id.accesskit_id() == grow) {
            let ring = focus_strokes(&full).into_iter().next().expect("the focused glyph button shows a ring");
            let center = egui::pos2(((grow_bounds.x0 + grow_bounds.x1) / 2.0) as f32, ((grow_bounds.y0 + grow_bounds.y1) / 2.0) as f32);
            assert!((ring.center().x - center.x).abs() < 1.0 && (ring.center().y - center.y).abs() < 1.0, "the ring is on the grow button: {ring:?}");
            grow_focused = true;
            break;
        }
    }
    assert!(grow_focused, "Tab reaches the grow button");
}

/// An accessible `SetValue` on an unfocused field is committed in that frame instead of being
/// forgotten and restored to the old text on the next frame.
#[test]
fn an_unfocused_accessible_set_value_commits_the_size() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let style = FontBoxStyle::from_visuals(&egui::Visuals::light());
    let families = vec!["Inter".to_string()];
    let labels =
        FontBoxLabels { font: "Font", size: "Font Size", grow: "Increase Font Size", shrink: "Decrease Font Size", clear: "Clear Formatting" };
    let (mut family, mut size) = ("Inter".to_string(), Some(11.0));
    let mut frame = |events: Vec<egui::Event>| {
        let input =
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(500.0, 400.0))), events, ..Default::default() };
        let mut out = FontBoxResponse::default();
        let mut full = ctx.run_ui(input, |ui| out = FontBox::new(&mut family, &mut size, &families, &style, labels).show(ui));
        full.textures_delta.clear();
        (out, full)
    };
    let (_, full) = frame(vec![]);
    let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    let targets: Vec<_> = update.nodes.iter().filter(|(_, n)| n.value() == Some("11")).map(|(id, _)| *id).collect();
    assert!(!targets.is_empty(), "the size field exposes its value");
    let events = targets
        .into_iter()
        .map(|target_node| {
            egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
                action: egui::accesskit::Action::SetValue,
                target_node,
                target_tree: egui::accesskit::TreeId::ROOT,
                data: Some(egui::accesskit::ActionData::Value("14".into())),
            })
        })
        .collect();
    let (response, _) = frame(events);
    assert!(response.size_changed, "the accessible value replacement is a change");
    assert_eq!(size, Some(14.0), "the accepted value reaches the caller");
}

#[test]
fn a_mixed_selection_shows_blank_fields_and_changes_nothing_by_itself() {
    let ctx = egui::Context::default();
    let (mut family, mut size) = (String::new(), None);
    for _ in 0..3 {
        let (r, _) = run(&ctx, &mut family, &mut size, vec![]);
        assert!(!r.family_changed && !r.size_changed && !r.clear_clicked);
    }
    assert_eq!((family.as_str(), size), ("", None));
}

/// Typing narrows the list; a click on a row picks it, even though the press takes focus from the
/// field before the row sees the click.
#[test]
fn a_row_in_the_narrowed_list_is_picked_by_a_click() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let (mut family, mut size) = (String::new(), Some(11.0));
    let (_, full) = run(&ctx, &mut family, &mut size, vec![]);
    // "Font" names the chevron; the text field is to its left.
    let chevron = centre(&full, "Font");
    let field = egui::pos2(chevron.x - 30.0, chevron.y);
    run(&ctx, &mut family, &mut size, vec![egui::Event::PointerMoved(field), click(field, true)]);
    run(&ctx, &mut family, &mut size, vec![click(field, false)]);
    run(&ctx, &mut family, &mut size, vec![egui::Event::Text("Geo".into())]);
    let (_, full) = run(&ctx, &mut family, &mut size, vec![]);
    let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    assert!(!update.nodes.iter().any(|(_, n)| n.label() == Some("Menlo")), "the list is narrowed to what matches");
    let row = centre(&full, "Georgia");
    run(&ctx, &mut family, &mut size, vec![egui::Event::PointerMoved(row), click(row, true)]);
    let (r, _) = run(&ctx, &mut family, &mut size, vec![click(row, false)]);
    assert!(r.family_changed, "the row's click is the pick");
    assert_eq!(family, "Georgia");
}

fn click(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }
}

#[test]
fn a_disabled_box_shows_its_hint_and_ignores_clicks() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let style = FontBoxStyle::from_visuals(&egui::Visuals::light());
    let labels =
        FontBoxLabels { font: "Font", size: "Font Size", grow: "Increase Font Size", shrink: "Decrease Font Size", clear: "Clear Formatting" };
    let (mut family, mut size) = (String::new(), None);
    let mut frame = |events: Vec<egui::Event>| {
        let input =
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(500.0, 400.0))), events, ..Default::default() };
        let mut out = FontBoxResponse::default();
        let mut full =
            ctx.run_ui(input, |ui| out = FontBox::new(&mut family, &mut size, &[], &style, labels).enabled(false).hint("Inter", 11.0).show(ui));
        full.textures_delta.clear();
        (out, full)
    };
    let (_, full) = frame(vec![]);
    let p = centre(&full, "Increase Font Size");
    frame(vec![egui::Event::PointerMoved(p), click(p, true)]);
    let (r, full) = frame(vec![click(p, false)]);
    assert!(!r.size_changed, "a disabled box does not change");
    let update = full.platform_output.accesskit_update.expect("accesskit");
    assert!(update.nodes.iter().any(|(_, n)| n.value() == Some("Inter")), "the hint is shown");
}

/// Typing in the size field commits when focus moves away, even though egui transfers focus at the
/// start of the next pass: the pending buffer has to outlive the frame that was editing.
#[test]
fn a_pending_size_survives_the_focus_transfer() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let (mut family, mut size) = ("Inter".to_string(), Some(11.0));
    let (_, full) = run(&ctx, &mut family, &mut size, vec![]);
    let chevron = centre(&full, "Font Size");
    let field = egui::pos2(chevron.x - 20.0, chevron.y);
    run(&ctx, &mut family, &mut size, vec![egui::Event::PointerMoved(field), click(field, true)]);
    run(&ctx, &mut family, &mut size, vec![click(field, false)]);
    run(&ctx, &mut family, &mut size, vec![egui::Event::Text("4".into())]);
    let tab = egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::SHIFT };
    let mut changed = false;
    for events in [vec![tab], vec![]] {
        let (r, _) = run(&ctx, &mut family, &mut size, events);
        changed |= r.size_changed;
    }
    assert!(changed, "leaving the field commits what was typed");
    assert_ne!(size, Some(11.0), "the typed size reached the caller");
}

/// Disabling the box while a family is being typed discards the pending text: the focus the disable
/// takes from the field is not a commit.
#[test]
fn disabling_the_box_discards_pending_text() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let style = FontBoxStyle::from_visuals(&egui::Visuals::light());
    let families = vec!["Inter".to_string(), "Georgia".to_string()];
    let labels =
        FontBoxLabels { font: "Font", size: "Font Size", grow: "Increase Font Size", shrink: "Decrease Font Size", clear: "Clear Formatting" };
    let (mut family, mut size) = ("Inter".to_string(), Some(11.0));
    let mut frame = |events: Vec<egui::Event>, enabled: bool| {
        let input =
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(500.0, 400.0))), events, ..Default::default() };
        let mut out = FontBoxResponse::default();
        let mut full = ctx.run_ui(input, |ui| out = FontBox::new(&mut family, &mut size, &families, &style, labels).enabled(enabled).show(ui));
        full.textures_delta.clear();
        (out, full)
    };
    let (_, full) = frame(vec![], true);
    let chevron = centre(&full, "Font");
    let field = egui::pos2(chevron.x - 30.0, chevron.y);
    frame(vec![egui::Event::PointerMoved(field), click(field, true)], true);
    frame(vec![click(field, false)], true);
    frame(vec![egui::Event::Text("Georgia".into())], true);
    for _ in 0..2 {
        let (r, _) = frame(vec![], false);
        assert!(!r.family_changed, "a disabled box reports no change");
    }
    drop(frame);
    assert_eq!(family, "Inter", "the abandoned text never reached the caller");
}

/// A parent `Ui` disabled while a family is being typed abandons the pending text as well: the
/// control is disabled either way, so the focus the disable takes from the field is not a commit.
#[test]
fn a_parent_disabled_ui_discards_pending_text() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let style = FontBoxStyle::from_visuals(&egui::Visuals::light());
    let families = vec!["Inter".to_string(), "Georgia".to_string()];
    let labels =
        FontBoxLabels { font: "Font", size: "Font Size", grow: "Increase Font Size", shrink: "Decrease Font Size", clear: "Clear Formatting" };
    let (mut family, mut size) = ("Inter".to_string(), Some(11.0));
    let mut frame = |events: Vec<egui::Event>, parent_enabled: bool| {
        let input =
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(500.0, 400.0))), events, ..Default::default() };
        let mut out = FontBoxResponse::default();
        let mut full = ctx.run_ui(input, |ui| {
            if !parent_enabled {
                ui.disable();
            }
            out = FontBox::new(&mut family, &mut size, &families, &style, labels).show(ui);
        });
        full.textures_delta.clear();
        (out, full)
    };
    let (_, full) = frame(vec![], true);
    let chevron = centre(&full, "Font");
    let field = egui::pos2(chevron.x - 30.0, chevron.y);
    frame(vec![egui::Event::PointerMoved(field), click(field, true)], true);
    frame(vec![click(field, false)], true);
    frame(vec![egui::Event::Text("Georgia".into())], true);
    for _ in 0..2 {
        let (r, _) = frame(vec![], false);
        assert!(!r.family_changed, "a disabled parent reports no change");
    }
    drop(frame);
    assert_eq!(family, "Inter", "the abandoned text never reached the caller");
}

/// A click outside the list closes it without discarding what was typed: the field loses focus on
/// the release, and the pending size is committed then, as it is when focus leaves by keyboard.
#[test]
fn a_click_outside_the_list_still_commits_the_typed_size() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let (mut family, mut size) = ("Inter".to_string(), Some(11.0));
    let (_, full) = run(&ctx, &mut family, &mut size, vec![]);
    let chevron = centre(&full, "Font Size");
    let field = egui::pos2(chevron.x - 20.0, chevron.y);
    run(&ctx, &mut family, &mut size, vec![egui::Event::PointerMoved(field), click(field, true)]);
    run(&ctx, &mut family, &mut size, vec![click(field, false)]);
    run(&ctx, &mut family, &mut size, vec![egui::Event::Text("4".into())]);
    // Far outside both the field and the list below it.
    let outside = egui::pos2(480.0, 380.0);
    run(&ctx, &mut family, &mut size, vec![egui::Event::PointerMoved(outside), click(outside, true)]);
    let mut changed = false;
    for events in [vec![click(outside, false)], vec![]] {
        let (r, _) = run(&ctx, &mut family, &mut size, events);
        changed |= r.size_changed;
    }
    assert!(changed, "the outside click commits the typed size");
    assert_ne!(size, Some(11.0), "the typed size reached the caller");
}

/// A field that merely has focus is not an edit: a value the caller changes under it survives the
/// focus leaving, instead of the value shown when focus arrived being written back.
#[test]
fn an_untouched_field_keeps_the_value_the_caller_changed() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let (mut family, mut size) = ("Inter".to_string(), Some(11.0));
    let (_, full) = run(&ctx, &mut family, &mut size, vec![]);
    let chevron = centre(&full, "Font Size");
    let field = egui::pos2(chevron.x - 20.0, chevron.y);
    run(&ctx, &mut family, &mut size, vec![egui::Event::PointerMoved(field), click(field, true)]);
    run(&ctx, &mut family, &mut size, vec![click(field, false)]);
    size = Some(24.0);
    let tab = egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::SHIFT };
    let mut changed = false;
    for events in [vec![tab], vec![]] {
        let (r, _) = run(&ctx, &mut family, &mut size, events);
        changed |= r.size_changed;
    }
    assert!(!changed, "an untouched field commits nothing");
    assert_eq!(size, Some(24.0), "the caller's newer value stands");
}

/// Enter in the same frame as the edit still commits: the TextEdit reports the change and
/// surrenders focus in that one pass, so the commit decision has to read the change, not only the
/// flag saved by an earlier pass.
#[test]
fn enter_in_the_same_frame_as_the_edit_commits_it() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let (mut family, mut size) = ("Inter".to_string(), Some(11.0));
    let (_, full) = run(&ctx, &mut family, &mut size, vec![]);
    let chevron = centre(&full, "Font Size");
    let field = egui::pos2(chevron.x - 20.0, chevron.y);
    run(&ctx, &mut family, &mut size, vec![egui::Event::PointerMoved(field), click(field, true)]);
    run(&ctx, &mut family, &mut size, vec![click(field, false)]);
    let enter = egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    let mut changed = false;
    for events in [vec![egui::Event::Text("4".into()), enter], vec![]] {
        let (r, _) = run(&ctx, &mut family, &mut size, events);
        changed |= r.size_changed;
    }
    assert!(changed, "Enter commits the edit made in the same frame");
    assert_ne!(size, Some(11.0), "the typed size reached the caller");
}

/// A glyph button fully clipped outside a scroll area drops focus, cannot be activated and reads
/// as disabled.
#[test]
fn a_clipped_glyph_button_drops_focus_and_ignores_activation() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let style = FontBoxStyle::from_visuals(&egui::Visuals::light());
    let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(200.0, 100.0));
    let clip = Rect::from_min_size(pos2(120.0, 0.0), vec2(80.0, 100.0));
    let frame = |events: Vec<egui::Event>, clip: Option<Rect>| -> (egui::FullOutput, egui::Id, bool) {
        let input = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
        let mut id = egui::Id::NULL;
        let mut clicked = false;
        let mut full = ctx.run_ui(input, |ui| {
            if let Some(clip) = clip {
                ui.set_clip_rect(clip);
            }
            let r = glyph_button(ui, &style, Glyph::Grow, "Increase Font Size");
            id = r.id;
            clicked = r.clicked();
        });
        full.textures_delta.clear();
        (full, id, clicked)
    };
    let (_, id, _) = frame(vec![], None);
    ctx.memory_mut(|m| m.request_focus(id));
    frame(vec![], None);
    assert_eq!(ctx.memory(|m| m.focused()), Some(id), "the glyph button takes focus before clipping");
    let (full, _, _) = frame(vec![], Some(clip));
    assert_ne!(ctx.memory(|m| m.focused()), Some(id), "a fully clipped glyph button drops focus");
    let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    let node = update.nodes.iter().map(|(_, n)| n).find(|n| n.label() == Some("Increase Font Size")).expect("the glyph node");
    assert!(node.is_disabled(), "the clipped glyph button reads as disabled");
    let enter = egui::Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    let (_, _, clicked) = frame(vec![enter], Some(clip));
    assert!(!clicked, "a clipped glyph button cannot be activated");
}

/// A fully clipped FontBox skips Tab navigation and never changes a value by keyboard.
#[test]
fn a_fully_clipped_font_box_is_skipped_by_tab_and_inert() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let style = FontBoxStyle::from_visuals(&egui::Visuals::light());
    let labels =
        FontBoxLabels { font: "Font", size: "Font Size", grow: "Increase Font Size", shrink: "Decrease Font Size", clear: "Clear Formatting" };
    let families = vec!["Inter".to_string(), "Georgia".to_string()];
    let (mut family, mut size) = ("Inter".to_string(), Some(11.0));
    let clipped = Rect::from_min_size(pos2(500.0, 500.0), vec2(10.0, 10.0));
    let mut frame = |events: Vec<egui::Event>| {
        let input =
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(500.0, 400.0))), events, ..Default::default() };
        let mut out = FontBoxResponse::default();
        let mut full = ctx.run_ui(input, |ui| {
            ui.set_clip_rect(clipped);
            out = FontBox::new(&mut family, &mut size, &families, &style, labels).clear(true).show(ui);
        });
        full.textures_delta.clear();
        let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on").clone();
        (out, update)
    };
    let frame_node = |update: &egui::accesskit::TreeUpdate, label: &str| {
        update.nodes.iter().map(|(_, n)| n.clone()).find(|n| n.label() == Some(label)).expect("the node")
    };
    let (_, update) = frame(vec![]);
    for label in ["Font", "Font Size", "Increase Font Size", "Decrease Font Size", "Clear Formatting"] {
        assert!(frame_node(&update, label).is_disabled(), "the clipped {label} control reads as disabled");
    }
    let tab = egui::Event::Key { key: Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    for _ in 0..8 {
        frame(vec![tab.clone()]);
    }
    assert!(ctx.memory(|m| m.focused()).is_none(), "Tab does not focus a fully clipped FontBox control");
    let enter = egui::Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    let (r, _) = frame(vec![enter]);
    assert!(!r.family_changed && !r.size_changed && !r.clear_clicked, "Enter activates nothing while clipped");
    assert_eq!((family.as_str(), size), ("Inter", Some(11.0)), "the values survive a clipped activation");
}

/// A FontBox control scrolled out of a horizontal scroll area is revealed when keyboard focus
/// reaches it.
#[test]
fn a_scrolled_out_font_box_control_scrolls_into_view_on_focus() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let style = FontBoxStyle::from_visuals(&egui::Visuals::light());
    let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(200.0, 100.0));
    let frame = |events: Vec<egui::Event>| -> (egui::Id, Rect, Rect) {
        let input = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
        let (mut target, mut control, mut viewport) = (egui::Id::NULL, Rect::NOTHING, Rect::NOTHING);
        let mut full = ctx.run_ui(input, |ui| {
            egui::ScrollArea::horizontal().max_width(40.0).min_scrolled_width(0.0).animated(false).show(ui, |ui| {
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Min), |ui| {
                    ui.add_space(100.0);
                    let r = glyph_button(ui, &style, Glyph::Grow, "Increase Font Size");
                    target = r.id;
                    control = r.rect;
                    viewport = ui.clip_rect();
                });
            });
        });
        full.textures_delta.clear();
        (target, control, viewport)
    };
    let (target, control, viewport) = frame(vec![]);
    assert!(control.left() >= viewport.right(), "the control starts scrolled out: {control:?} vs {viewport:?}");
    let tab = egui::Event::Key { key: Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    frame(vec![tab]);
    assert_eq!(ctx.memory(|m| m.focused()), Some(target), "Tab reaches the scrolled-out FontBox control");
    let mut control = control;
    let mut viewport = viewport;
    for _ in 0..3 {
        let (_, c, v) = frame(vec![]);
        control = c;
        viewport = v;
    }
    let visible = viewport.intersect(control).width() >= control.width() - 0.5;
    assert!(visible, "focusing the scrolled-out control scrolls it into view: {control:?} vs {viewport:?}");
}

/// Clipping a field while its text is being edited discards the pending edit instead of
/// committing it when the focus is lost.
#[test]
fn clipping_a_field_while_editing_discards_its_pending_text() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let style = FontBoxStyle::from_visuals(&egui::Visuals::light());
    let labels =
        FontBoxLabels { font: "Font", size: "Font Size", grow: "Increase Font Size", shrink: "Decrease Font Size", clear: "Clear Formatting" };
    let families = vec!["Inter".to_string(), "Georgia".to_string()];
    let (mut family, mut size) = ("Inter".to_string(), Some(11.0));
    let clip_away = Rect::from_min_size(pos2(600.0, 600.0), vec2(10.0, 10.0));
    let mut frame = |events: Vec<egui::Event>, clip: Option<Rect>| -> (FontBoxResponse, egui::FullOutput, Option<f32>) {
        let input =
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(500.0, 400.0))), events, ..Default::default() };
        let mut out = FontBoxResponse::default();
        let mut full = ctx.run_ui(input, |ui| {
            if let Some(clip) = clip {
                ui.set_clip_rect(clip);
            }
            out = FontBox::new(&mut family, &mut size, &families, &style, labels).show(ui);
        });
        full.textures_delta.clear();
        (out, full, size)
    };
    let (_, full, _) = frame(vec![], None);
    let chevron = centre(&full, "Font Size");
    let field = egui::pos2(chevron.x - 20.0, chevron.y);
    frame(vec![egui::Event::PointerMoved(field), click(field, true)], None);
    frame(vec![click(field, false)], None);
    frame(vec![egui::Event::Text("4".into())], None);
    let (r, _, size_after) = frame(vec![], Some(clip_away));
    assert!(!r.size_changed, "clipping the edited field does not commit its pending text");
    assert_eq!(size_after, Some(11.0), "the model keeps its value");
    let (r, _, size_after) = frame(vec![], Some(clip_away));
    assert!(!r.size_changed, "the aborted edit never commits while clipped");
    assert_eq!(size_after, Some(11.0), "the model still keeps its value");
    let (r, _, size_after) = frame(vec![], None);
    assert!(!r.size_changed, "the pending text was discarded, not restored when visible again");
    assert_eq!(size_after, Some(11.0), "the model still keeps its value");
    let tab = egui::Event::Key { key: Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    let (r, _, size_after) = frame(vec![tab], None);
    assert!(!r.size_changed, "leaving the restored field commits nothing");
    assert_eq!(size_after, Some(11.0), "the model still keeps its value");
}

/// Escape from a focused list row closes the list, consumes Escape and returns focus to the
/// chevron opener.
#[test]
fn escape_from_a_focused_list_row_returns_focus_to_the_opener() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let style = FontBoxStyle::from_visuals(&egui::Visuals::light());
    let families = vec!["Inter".to_string(), "Georgia".to_string()];
    let labels =
        FontBoxLabels { font: "Font", size: "Font Size", grow: "Increase Font Size", shrink: "Decrease Font Size", clear: "Clear Formatting" };
    let (mut family, mut size) = ("Inter".to_string(), Some(11.0));
    let mut frame = |events: Vec<egui::Event>| {
        let input =
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(500.0, 400.0))), events, ..Default::default() };
        let mut out = FontBoxResponse::default();
        let mut full = ctx.run_ui(input, |ui| out = FontBox::new(&mut family, &mut size, &families, &style, labels).show(ui));
        full.textures_delta.clear();
        (out, full)
    };
    let listed = |full: &egui::FullOutput, label: &str| {
        full.platform_output.accesskit_update.as_ref().is_some_and(|u| u.nodes.iter().any(|(_, n)| n.label() == Some(label)))
    };
    let focus_label = |full: &egui::FullOutput| -> Option<String> {
        let focused = ctx.memory(|m| m.focused())?;
        let update = full.platform_output.accesskit_update.as_ref()?;
        update.nodes.iter().find(|(id, _)| *id == focused.accesskit_id()).and_then(|(_, n)| n.label().map(str::to_string))
    };
    let (_, full) = frame(vec![]);
    let chevron_node = full
        .platform_output
        .accesskit_update
        .as_ref()
        .and_then(|u| u.nodes.iter().find(|(_, n)| n.label() == Some("Font Size") && n.role() == egui::accesskit::Role::ComboBox).map(|(id, _)| *id))
        .expect("the size chevron is a node");
    let tab = egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    let mut opener = None;
    for _ in 0..8 {
        frame(vec![tab.clone()]);
        frame(vec![]);
        if let Some(id) = ctx.memory(|m| m.focused())
            && id.accesskit_id() == chevron_node
        {
            opener = Some(id);
            break;
        }
    }
    let opener = opener.expect("Tab reaches the size chevron");
    let enter = egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    frame(vec![enter]);
    let (_, full) = frame(vec![]);
    assert!(listed(&full, "10.5"), "the size list is open with its presets");
    let is_row = |label: &str| matches!(label, "8" | "9" | "10" | "10.5" | "11" | "12");
    let mut row_focused = false;
    for _ in 0..6 {
        frame(vec![tab.clone()]);
        let (_, full) = frame(vec![]);
        if focus_label(&full).is_some_and(|label| is_row(&label)) {
            row_focused = true;
            break;
        }
    }
    assert!(row_focused, "Tab moves focus to a list row");
    for _ in 0..3 {
        let (_, full) = frame(vec![]);
        assert!(focus_label(&full).is_some_and(|label| is_row(&label)), "the row keeps focus across frames");
    }
    let esc = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    let (r, _) = frame(vec![esc]);
    assert!(!r.family_changed && !r.size_changed, "Escape commits nothing");
    let (_, full) = frame(vec![]);
    assert_eq!(ctx.memory(|m| m.focused()), Some(opener), "focus returns to the chevron that opened the list");
    assert!(!listed(&full, "10.5"), "the size list is closed");
}

/// A row focused outside the popup viewport scrolls into view.
#[test]
fn a_focused_family_row_scrolls_into_view() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let style = FontBoxStyle::from_visuals(&egui::Visuals::light());
    let families: Vec<String> = (0..30).map(|i| format!("Family {i:02}")).collect();
    let labels =
        FontBoxLabels { font: "Font", size: "Font Size", grow: "Increase Font Size", shrink: "Decrease Font Size", clear: "Clear Formatting" };
    let (mut family, mut size) = ("Family 00".to_string(), Some(11.0));
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 160.0));
    let mut frame = |events: Vec<egui::Event>| {
        let input = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
        let mut out = FontBoxResponse::default();
        let mut full = ctx.run_ui(input, |ui| out = FontBox::new(&mut family, &mut size, &families, &style, labels).show(ui));
        full.textures_delta.clear();
        (out, full)
    };
    let (_, full) = frame(vec![]);
    let chevron_node = full
        .platform_output
        .accesskit_update
        .as_ref()
        .and_then(|u| u.nodes.iter().find(|(_, n)| n.label() == Some("Font") && n.role() == egui::accesskit::Role::ComboBox).map(|(id, _)| *id))
        .expect("the family chevron is a node");
    let tab = egui::Event::Key { key: Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    let mut opener = None;
    for _ in 0..6 {
        frame(vec![tab.clone()]);
        frame(vec![]);
        if let Some(id) = ctx.memory(|m| m.focused())
            && id.accesskit_id() == chevron_node
        {
            opener = Some(id);
            break;
        }
    }
    opener.expect("Tab reaches the family chevron");
    let enter = egui::Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    frame(vec![enter]);
    let mut reached = false;
    for _ in 0..14 {
        frame(vec![tab.clone()]);
        let (_, full) = frame(vec![]);
        if let Some(focused) = ctx.memory(|m| m.focused())
            && let Some(update) = full.platform_output.accesskit_update.as_ref()
            && let Some(label) = update.nodes.iter().find(|(id, _)| *id == focused.accesskit_id()).and_then(|(_, n)| n.label())
            && label == "Family 12"
        {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab reaches a row far down the family list");
    for _ in 0..6 {
        frame(vec![]);
    }
    let (_, full) = frame(vec![]);
    let focused = ctx.memory(|m| m.focused()).expect("a row holds focus");
    let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    let bounds = update.nodes.iter().find(|(id, _)| *id == focused.accesskit_id()).and_then(|(_, n)| n.bounds()).expect("the focused row has bounds");
    let row_top = bounds.y0 as f32;
    let row_bottom = bounds.y1 as f32;
    assert!(row_top >= 0.0 && row_bottom <= screen.height(), "the focused row scrolls into the viewport: {bounds:?}");
}
