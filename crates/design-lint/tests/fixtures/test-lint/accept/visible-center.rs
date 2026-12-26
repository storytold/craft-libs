//! Whole rects in view, centers that find a shape or a place to click, and rects that a view cuts on purpose.

#[trial]
fn the_keyboard_scrolls_the_popup_to_the_active_row() {
    let row = fx.by_label(&active).expect("the active row is accessible").rect;
    let ink = shapes.iter().find(|text| row.contains(text.rect.center()) && text.clip.contains(text.rect.center())).expect("its text").rect;
    assert!(clip.expand(0.01).contains_rect(row) && row.contains_rect(ink), "the row is in view: {:?}", clip.contains(row.center()));
    assert!(texts.iter().any(|run| run.text == "Sample" && row.contains(run.rect.center())), "the row shows its sample");
}

#[trial]
fn a_click_needs_the_center_in_view() {
    assert!(fixture.shown().contains(opening.center()));
    fixture.frame(vec![moved(opening.center())]).frame(vec![wheel(-400.0)]).settle();
    let row = fixture.by_label("Row 0").expect("the first row is built");
    assert!(view.contains(row.rect.center()));
    fixture.click(&row).settle();
    assert_eq!(picked(), 0);
}

/// A click or a move inside an assertion or in a printed value aims at the center like any other.
#[trial]
fn a_checked_click_needs_the_center_in_view() {
    assert!(view.contains(row.rect.center()));
    assert!(fixture.click(&row).settle().by_label("Opened").is_some());
    assert!(view.contains(tab.center()));
    assert_eq!(fixture.click_at(tab.center()).picked(), 1);
    assert!(view.contains(link.center()));
    dbg!(fixture.move_to(link.center()));
    assert!(view.contains(icon.center()));
    let at = dbg!(icon.center());
    fixture.click_at(at);
    assert!(view.contains(badge.center()));
    rig.command(&format!("click {:?}", badge.center()));
}

/// The row is taller than the view, so its edges are outside.
#[trial]
fn the_middle_of_a_tall_row_is_in_view() {
    assert!(tall.top() < view.top() && view.contains(tall.center()), "the row's middle is visible: {tall:?} {view:?}");
    assert!(wide.width() > view.width());
    assert!(view.contains(wide.center()));
    assert_eq!(double.height(), 2.0 * view.height());
    assert!(view.contains(double.center()));
}

#[trial]
fn a_row_scrolled_away_is_not_in_view() {
    assert!(!fixture.shown().contains(link.center()));
    assert!(!fixture.by_label("GitHub").is_some_and(|link| fixture.shown().contains(link.center())));
}

/// A clip of the timeline is a control. The clip of another clip and an area's middle are no controls in a view.
#[trial]
fn other_rects_with_a_center() {
    let clip = fixture.by_label("alpha").expect("the clip is in view").rect;
    assert!(clip.contains(line.center()), "the line lies on its clip: {line:?} in {clip:?}");
    let view = keyed(&fixture, "mixer.0.volume").expect("the fader");
    assert!(view.contains(tick.center()), "the tick lies on the fader");
    let own =canvas_clip.contains_rect(actual_clip) && actual_clip.contains(canvas_clip.center());
    assert!(own, "the content keeps a visible clip");
    assert!(view_button.contains(icon.center()));
    assert!(view.y_range().contains(label.center().y), "the label is on the view's line");
    assert!(middle.contains(line.center()));
}
