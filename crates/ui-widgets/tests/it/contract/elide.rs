//! One-line cuts: each keeps the part of the text its place names and is no wider than its room.

use craft_i18n::Direction;
use craft_ui::contract::Show as _;
use craft_ui::display::{Elide, Text};
use craft_ui::testing::{Fixture, trial};
use egui::Shape;

/// The text `elide` shows of `text` in a room `width` wide in `direction`, and the width it takes.
fn shown(text: &str, elide: Elide, width: f32, direction: Direction) -> (String, f32) {
    let owned = text.to_owned();
    let mut fixture = Fixture::new(move |ui| {
        Text::new(owned.clone()).elide(elide).show(ui);
    });
    fixture.direction(direction).room(egui::vec2(width, 40.0)).settle();
    let galley = fixture
        .frame_shapes()
        .iter()
        .find_map(|shape| match shape {
            Shape::Text(text) => Some(text.galley.clone()),
            _ => None,
        })
        .expect("the text paints");
    (galley.job.text.clone(), galley.size().x)
}

#[trial]
fn each_cut_keeps_the_part_its_place_names_within_the_room() {
    let name = "IMG_2024_summer_holiday_final_edit_version_two.psd";
    let width = 120.0;
    let (start, at_start) = shown(name, Elide::Start, width, Direction::Ltr);
    assert!(start.starts_with('\u{2026}') && start.ends_with("two.psd"), "a start cut keeps the end: {start}");
    let (middle, at_middle) = shown(name, Elide::Middle, width, Direction::Ltr);
    let (head, tail) = middle.split_once('\u{2026}').expect("a middle cut shows the ellipsis");
    assert!(name.starts_with(head) && name.ends_with(tail) && !tail.is_empty(), "a middle cut keeps both ends: {middle}");
    assert!(head.chars().count() > tail.chars().count(), "a middle cut keeps more of the start than the end: {middle}");
    let path = "/home/ada/Pictures/2026/Summer/holiday.psd";
    let (folders, at_folders) = shown(path, Elide::Path, width, Direction::Ltr);
    assert!(
        folders.starts_with('\u{2026}') && folders.ends_with("/holiday.psd") && path.ends_with(&folders[3..]),
        "a path cut drops leading folders: {folders}"
    );
    for at in [at_start, at_middle, at_folders] {
        assert!(at <= width, "a cut fits its room");
    }
    let (whole, _) = shown("holiday.psd", Elide::Path, width, Direction::Ltr);
    assert_eq!(whole, "holiday.psd", "a text that fits is not cut");
}

#[trial]
fn a_name_cut_keeps_the_extension_whole_where_a_middle_cut_loses_it() {
    let name = "IMG_2024_summer_holiday_final_edit_version_two.jpeg";
    let mut lost = 0;
    for width in [50.0, 60.0, 70.0, 80.0, 100.0, 120.0, 160.0] {
        let (cut, at) = shown(name, Elide::Name, width, Direction::Ltr);
        let (head, tail) = cut.split_once('\u{2026}').expect("a name cut shows the ellipsis");
        assert!(at <= width, "a name cut fits its room: {cut}");
        assert!(name.starts_with(head) && !head.is_empty(), "it keeps the start of the name: {cut}");
        assert!(tail.ends_with(".jpeg") && name.ends_with(tail), "and the extension whole ({width}): {cut}");
        let (middle, _) = shown(name, Elide::Middle, width, Direction::Ltr);
        assert!(cut.chars().count() >= middle.chars().count().saturating_sub(1), "without showing much less of the name: {cut} / {middle}");
        lost += usize::from(!middle.ends_with(".jpeg"));
    }
    assert!(lost > 0, "a middle cut loses the extension in some of these rooms");
    // Text without an extension is cut as a middle cut cuts it.
    for plain in ["A sentence that ends with a full stop and is long.", "Version 2. final draft of the long summer holiday plan"] {
        assert_eq!(shown(plain, Elide::Name, 100.0, Direction::Ltr).0, shown(plain, Elide::Middle, 100.0, Direction::Ltr).0);
    }
    // In a room too narrow for the extension and a character before it, something of the name still shows.
    let (least, at_least) = shown(name, Elide::Name, 24.0, Direction::Ltr);
    assert!(least.contains('\u{2026}') && at_least <= 24.0, "{least}");
}

#[trial]
fn a_name_cut_keeps_a_narrow_extension_after_wide_letters_in_every_room_it_fits() {
    // The cut one character short of keeping the extension shows a wide letter in its place and is the wider one: a
    // search that stops at the first cut too wide would lose the extension in these rooms.
    for (name, extension) in
        [("WWWWWWWWWWWWWWWWWWWWWWWW.jpeg", ".jpeg"), ("MMMMMMMMMMMMMMMM.tiff", ".tiff"), ("IMG_2024_summer_holiday.jpeg", ".jpeg")]
    {
        let least: String = name.chars().take(1).chain(['\u{2026}']).chain(extension.chars()).collect();
        let (_, least_width) = shown(&least, Elide::Name, 400.0, Direction::Ltr);
        let mut kept = 0;
        for room in 30..=90 {
            let room = room as f32;
            let (cut, at) = shown(name, Elide::Name, room, Direction::Ltr);
            assert!(at <= room, "a name cut fits its room ({room}): {cut}");
            if room >= least_width.ceil() {
                assert!(cut.ends_with(extension), "room {room} holds a letter, the ellipsis and the extension ({least_width}): {cut}");
                kept += 1;
            }
        }
        assert!(kept > 0, "some of the rooms hold the extension: {name}");
    }
}

#[trial]
fn a_name_cut_keeps_the_number_that_tells_two_photos_of_a_shoot_apart() {
    let (one, two) = ("holiday-2026-12-24_DSC_0123.NEF", "holiday-2026-12-24_DSC_0124.NEF");
    // The least a cut can show of the number, and the least that shows all of it after a letter of the name.
    let (_, digit) = shown("\u{2026}3.NEF", Elide::Name, 400.0, Direction::Ltr);
    let (_, whole) = shown("h\u{2026}0123.NEF", Elide::Name, 400.0, Direction::Ltr);
    let (mut told, mut whole_kept) = (0, 0);
    for room in 30..=150 {
        let room = room as f32;
        let ((a, a_width), (b, b_width)) = (shown(one, Elide::Name, room, Direction::Ltr), shown(two, Elide::Name, room, Direction::Ltr));
        assert!(a_width <= room && b_width <= room, "the cuts fit their room ({room}): {a} / {b}");
        // One digit is no wider than another in the interface font, so a pixel of slack covers the two names.
        if room >= digit.ceil() + 1.0 {
            assert!(a.ends_with("3.NEF") && b.ends_with("4.NEF"), "room {room} holds a digit and the extension ({digit}): {a} / {b}");
            assert_ne!(a, b, "so the two photos read apart ({room})");
            told += 1;
        }
        if room >= whole.ceil() + 1.0 {
            let (head, tail) = a.split_once('\u{2026}').expect("the ellipsis");
            assert!(!head.is_empty() && one.starts_with(head) && tail.ends_with("0123.NEF"), "room {room} holds the whole number ({whole}): {a}");
            whole_kept += 1;
        }
    }
    assert!(told > whole_kept && whole_kept > 0, "some rooms hold only digits of the number, some all of it: {told} / {whole_kept}");
}

#[trial]
fn an_end_cut_of_right_to_left_text_keeps_its_logical_start() {
    let name = "שם קובץ ארוך מאוד שלא נכנס בשורה אחת של הפאנל.psd";
    for direction in [Direction::Rtl, Direction::Ltr] {
        let (cut, _) = shown(name, Elide::End, 120.0, direction);
        let head = cut.trim_end_matches('\u{200f}').strip_suffix('\u{2026}').expect("the ellipsis ends the logical text");
        assert!(name.starts_with(head.trim_end()) && !head.is_empty(), "the cut keeps the start ({direction:?}): {cut}");
    }
}
