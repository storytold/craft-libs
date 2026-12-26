//! craft-font-manager's `picker.rs` and craft-ui-shell's `start.rs`, which passed while the edge of the view cut the row.

#[trial]
fn the_keyboard_scrolls_the_popup_to_the_active_row() {
    let shapes = fx.frame_clipped_shapes();
    let row = fx.by_label(&active).expect("the active row is accessible").rect;
    assert!(row.height() > 0.0, "the active row is visible in the list: {row:?}");
    assert!(
        shapes.iter().any(|(clip, shape)| {
            matches!(shape, egui::Shape::Text(text) if text.galley.job.text == active
            && row.contains(text.visual_bounding_rect().center()) && clip.contains(text.visual_bounding_rect().center()))
        }),
        "the active row's text is painted inside the viewport: {row:?}"
    );
}

#[trial]
fn a_short_home_rail_scrolls_to_its_community_links() {
    let link = fixture.by_label("GitHub").expect("the end of the rail can be scrolled into view");
    assert!(fixture.shown().contains(link.center()), "the link sits inside the short rail: {:?}", link.rect);
}

#[trial]
fn views_of_other_names() {
    let seen = clip_rect.contains(row.center());
    assert!(seen, "{:?}", row.center());
    assert!(run.clip.contains(run.rect.center()) && run.text == "Sample");
    assert!(rows.iter().all(|row| viewport.expand(1.0).contains(row.rect.center())));
    assert!(fixture.by_label("Inter").is_some_and(|row| scroll_view.contains(row.center())));
    assert_eq!(viewport.contains(heading.center()), true);
    assert!(footer.intersects(viewport) && viewport.contains(footer.center()));
    let visible = panel.visible().expect("the panel is open");
    assert!(visible.contains(header.center()));
    let view = keyed(&fixture, "mixer.scroll").expect("the strips' view");
    assert!(view.contains(control.center()), "the control shows in the view");
}

/// A center that is printed or only checked is no place that the test clicks.
#[trial]
fn a_printed_center_is_not_a_click() {
    dbg!(row.center());
    assert!(view.contains(row.center()));
    println!("{:?}", link.rect.center());
    assert!(view.contains(link.rect.center()));
    let Some(text) = texts.first() else { panic!("no text at {:?}", icon.center()) };
    assert!(view.contains(icon.center()), "{text:?}");
    assert!(is_valid_point(tab.center()));
    assert!(view.contains(tab.center()));
    assert_eq!(transform_point(footer.center()), expected);
    assert!(view.contains(footer.center()));
    assert_eq!(hover_fill(&badge), None);
    assert!(view.contains(badge.center()));
}
