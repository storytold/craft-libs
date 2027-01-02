//! The font picker's flows: style rows under an expanded family, served families and the rested report, similar
//! fonts, and the host's rows.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};

use craft_behavior::{GESTURE_GAP, MotionMode, PartKey, Preview};
use craft_font_manager::craft_font_catalog::{Limits, Os, Source};
use craft_font_manager::missing::MissingFontsWords;
use craft_font_manager::picker::{
    FamilyInfos, FamilyRow, FamilySet, FilterLayout, FontClass, FontFilters, FontPicker, FontPickerKind, FontPickerSettings, FontPickerWords,
    FontPreviewSize, FontScript, HostFontGroup, HostFontRow, IndicFontPreset, MissingAdvice, NameClick, SIMILAR_COUNT, SampleText, family_rows,
};
use craft_font_manager::{Catalog, FontEnv};
use craft_theme::{Contrast, Mode, Variant};
use craft_ui::buttons::{Button, ControlPlace, PushButtonLook};
use craft_ui::contract::tooltip::DELAY;
use craft_ui::contract::{Bind, Entry, Show as _};
use craft_ui::fonts::FontRef;
use craft_ui::runtime::env::{Label, RootEnv, with_env};
use craft_ui::runtime::focus::{FocusTarget, request};
use craft_ui::runtime::frame::take_output;
use craft_ui::style::Adjust;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::pointer::{moved, press, release, secondary, trackpad, wheel_lines};
use craft_ui::testing::{Fixture, Room, last_frame_derived_builds, trial};
use craft_ui::text::{FieldStyle, NumberField, NumberPick};
use egui::{Color32, Event, Key, Modifiers, Shape};

const INTER_REGULAR: &[u8] = include_bytes!("../../../ui-contract/fonts/inter/Inter-Regular.ttf");
const INTER_SEMIBOLD: &[u8] = include_bytes!("../../../ui-contract/fonts/inter/Inter-SemiBold.ttf");

pub(crate) fn catalog_of(faces: &[&[u8]]) -> Arc<Catalog> {
    let catalog = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    for bytes in faces {
        catalog.add_bytes(bytes.to_vec(), Source::Bundled, &Limits::default()).expect("a font file");
    }
    catalog.rescan();
    catalog
}

/// What the picker reported over the passes.
#[derive(Default)]
struct Seen {
    family: String,
    picks: Vec<(String, Option<String>)>,
    rested: Vec<String>,
    /// The family the open list proposes as a live preview, as the last pass reported it.
    preview: Option<String>,
    /// The style the preview shows, as the pass that last reported a preview gave it.
    preview_style: Option<String>,
    actions: Vec<usize>,
    /// The id of the shown picker, as the last pass reported it.
    id: Option<egui::Id>,
    /// The keys of the host rows picked, in order.
    host_picks: Vec<String>,
}

fn rig(catalog: Arc<Catalog>, served: Vec<String>) -> (Fixture, Rc<RefCell<Seen>>) {
    rig_full(catalog, served, FontPickerSettings::default(), None, Vec::new(), None)
}

/// A rig whose picker keeps `settings` and, when given, `filters`.
fn rig_with(catalog: Arc<Catalog>, served: Vec<String>, settings: FontPickerSettings, filters: Option<FontFilters>) -> (Fixture, Rc<RefCell<Seen>>) {
    rig_full(catalog, served, settings, filters, Vec::new(), None)
}

/// A picker with one host group (without a heading) per entry of `host`, showing the host row `current_host` as its
/// value when given.
fn rig_with_host(
    catalog: Arc<Catalog>,
    served: Vec<String>,
    host: Vec<Vec<HostFontRow>>,
    current_host: Option<String>,
) -> (Fixture, Rc<RefCell<Seen>>) {
    rig_full(catalog, served, FontPickerSettings::default(), None, host, current_host)
}

fn rig_full(
    catalog: Arc<Catalog>,
    served: Vec<String>,
    settings: FontPickerSettings,
    filters: Option<FontFilters>,
    host: Vec<Vec<HostFontRow>>,
    current_host: Option<String>,
) -> (Fixture, Rc<RefCell<Seen>>) {
    let seen = Rc::new(RefCell::new(Seen::default()));
    let shown = Rc::clone(&seen);
    let (mut settings, mut filters) = (settings, filters);
    let mut fx = Fixture::new(move |ui| {
        let mut seen = shown.borrow_mut();
        let groups: Vec<HostFontGroup<'_>> = host.iter().map(|rows| HostFontGroup::new(None, rows)).collect();
        let mut picker = FontPicker::new("Font family", Bind::bound(&mut seen.family), &catalog)
            .settings(Bind::bound(&mut settings))
            .served(&served)
            .host(&groups);
        if let Some(filters) = filters.as_mut() {
            picker = picker.filters(Bind::bound(filters));
        }
        if let Some(key) = &current_host {
            picker = picker.current_host(key.clone());
        }
        let out = picker.show(ui);
        seen.id = Some(out.edit.response.id);
        match out.preview {
            Preview::Shows(family) => {
                seen.preview = Some(family);
                seen.preview_style = out.preview_style;
            }
            Preview::Ended => (seen.preview, seen.preview_style) = (None, None),
            _ => {}
        }
        if let Some(family) = out.picked {
            seen.picks.push((family, out.picked_style));
        }
        seen.rested.extend(out.rested);
        seen.host_picks.extend(out.host_picked);
    });
    fx.in_room(Room::Window);
    fx.settle();
    (fx, seen)
}

pub(crate) fn open(fx: &mut Fixture) {
    fx.key(Key::Tab, Modifiers::NONE);
    fx.key(Key::ArrowDown, Modifiers::ALT);
    fx.settle();
}

fn secondary_click(fx: &mut Fixture, at: egui::Pos2) {
    fx.frame(vec![moved(at)]);
    fx.frame(vec![secondary(at, true)]);
    fx.frame(vec![secondary(at, false)]);
    fx.settle();
}

fn present(fx: &Fixture, text: &str) -> bool {
    fx.by_label(text).is_some() || fx.texts().iter().any(|painted| painted.text == text)
}

/// A selection of several families leaves the family field empty, on screen and to assistive technology, as the
/// reference applications do: no family name and no word stands in for it.
#[trial]
fn a_mixed_family_shows_an_empty_field() {
    let catalog = catalog_of(&[INTER_REGULAR]);
    let mut family = craft_behavior::Mixed::<String>::Mixed;
    let mut fx = Fixture::new(move |ui| {
        FontPicker::new("Font family", Bind::bound_mixed(&mut family), &catalog).show(ui);
    });
    fx.in_room(Room::Window);
    fx.settle();
    let field = fx.by_role(craft_ui::runtime::access::Role::COMBO_BOX).into_iter().next().expect("the family field");
    assert!(fx.tree().value_of(field.node).is_none_or(str::is_empty), "the mixed family has no accessible value");
    let words: Vec<String> = fx
        .texts()
        .iter()
        .filter(|painted| field.rect.contains_rect(painted.rect) && painted.text.chars().any(char::is_alphabetic))
        .map(|painted| painted.text.clone())
        .collect();
    assert!(words.is_empty(), "the field paints no text: {words:?}");
}

#[trial]
fn a_style_row_under_an_expanded_family_picks_family_and_style_once() {
    let (mut fx, seen) = rig(catalog_of(&[INTER_REGULAR, INTER_SEMIBOLD]), vec![]);
    open(&mut fx);
    assert!(!present(&fx, "SemiBold"), "styles hide until the family opens");
    // Focus stays in the field, whose caret keeps Left and Right: the family opens through its row's expand request.
    let inter = fx.by_label("Inter").expect("the Inter row");
    fx.access(AccessActionKind::Expand, &inter);
    fx.settle();
    assert!(present(&fx, "SemiBold"), "the open family lists its styles");

    let style = fx.by_label("SemiBold").expect("the style row");
    fx.click(&style);
    fx.settle();
    assert_eq!(seen.borrow().picks, [("Inter".to_owned(), Some("SemiBold".to_owned()))], "one commit with family and style");
    assert!(!present(&fx, "SemiBold"), "the list closed");

    open(&mut fx);
    assert!(!present(&fx, "SemiBold"), "the expanded set is gone when the list reopens");
}

/// The style rows an expanded family lists, top to bottom.
fn style_rows(fx: &Fixture, styles: &[&str]) -> Vec<String> {
    let mut shown: Vec<_> = styles.iter().filter_map(|style| fx.by_label(style).map(|row| (row.rect.top(), (*style).to_owned()))).collect();
    shown.sort_by(|a, b| a.0.total_cmp(&b.0));
    shown.into_iter().map(|(_, style)| style).collect()
}

/// A click on a family row picks the family in its first listed style, the first row under its chevron, as the
/// reference applications do: from Arial Bold, a click on Cambria gives Cambria Regular, not Cambria Bold.
#[trial]
fn a_family_row_click_picks_the_familys_first_listed_style() {
    let (mut fx, seen) = rig(catalog_of(&[INTER_SEMIBOLD, INTER_REGULAR]), vec![]);
    open(&mut fx);
    let inter = fx.by_label("Inter").expect("the Inter row");
    fx.access(AccessActionKind::Expand, &inter);
    fx.settle();
    let listed = style_rows(&fx, &["Regular", "SemiBold"]);
    assert_eq!(listed.len(), 2, "the open family lists both styles: {listed:?}");
    fx.key(Key::Escape, Modifiers::NONE);
    fx.settle();

    open(&mut fx);
    assert!(!present(&fx, "SemiBold"), "the family is closed again");
    let inter = fx.by_label("Inter").expect("the Inter row");
    fx.click(&inter);
    fx.settle();
    assert_eq!(seen.borrow().picks, [("Inter".to_owned(), listed.first().cloned())], "the family in its first listed style");
    assert_eq!(seen.borrow().family, "Inter");
}

/// A family name typed into the field and committed with Enter picks the family alone: the host keeps its style
/// logic for a typed name.
#[trial]
fn a_typed_name_picks_no_style_and_a_row_clicked_under_a_query_does() {
    let (mut fx, seen) = rig(catalog_of(&[INTER_REGULAR, INTER_SEMIBOLD, epaint_default_fonts::HACK_REGULAR]), vec![]);
    let field = fx.by_label("Font family").expect("the family field");
    fx.click(&field);
    fx.settle();
    fx.type_text("Inter");
    fx.settle();
    fx.key(Key::Enter, Modifiers::NONE);
    fx.settle();
    assert_eq!(seen.borrow().picks, [("Inter".to_owned(), None)], "the typed name picks the family without a style");

    // A click on a family row the typed query lists is a row pick: the family's first listed style.
    let (mut fx, seen) = rig(catalog_of(&[INTER_REGULAR, epaint_default_fonts::HACK_REGULAR]), vec![]);
    let field = fx.by_label("Font family").expect("the family field");
    fx.click(&field);
    fx.settle();
    fx.type_text("Int");
    fx.settle();
    let inter = fx.by_label("Inter").expect("the typed query lists Inter");
    fx.click(&inter);
    fx.settle();
    assert_eq!(seen.borrow().picks, [("Inter".to_owned(), Some("Regular".to_owned()))], "the clicked row picks its first style");
}

/// An accessibility click on a family row a typed query lists is a row pick too: the family's first listed style.
#[trial]
fn an_accessibility_click_on_a_row_under_a_query_picks_its_first_style() {
    let (mut fx, seen) = rig(catalog_of(&[INTER_REGULAR, epaint_default_fonts::HACK_REGULAR]), vec![]);
    let field = fx.by_label("Font family").expect("the family field");
    fx.click(&field);
    fx.settle();
    fx.type_text("Int");
    fx.settle();
    let inter = fx.by_label("Inter").expect("the typed query lists Inter");
    fx.access(AccessActionKind::Click, &inter).settle();
    assert_eq!(seen.borrow().picks, [("Inter".to_owned(), Some("Regular".to_owned()))], "the clicked row picks its first style");
}

/// Enter on a typed name stays a typed name while a pointer button is held outside the rows (here in the field): only
/// a click on a row makes the pick a row pick.
#[trial]
fn a_typed_name_committed_while_the_pointer_is_held_in_the_field_picks_no_style() {
    let (mut fx, seen) = rig(catalog_of(&[INTER_REGULAR, INTER_SEMIBOLD, epaint_default_fonts::HACK_REGULAR]), vec![]);
    let field = fx.by_label("Font family").expect("the family field");
    fx.click(&field);
    fx.settle();
    fx.type_text("Inter");
    fx.settle();
    let field = fx.by_label("Font family").expect("the family field");
    fx.press(&field);
    fx.key(Key::Enter, Modifiers::NONE);
    fx.release(&field);
    fx.settle();
    assert_eq!(seen.borrow().picks, [("Inter".to_owned(), None)], "the typed name picks the family without a style");
}

/// A query typed and then deleted leaves no typed name: Enter on the lead family row is a row pick, the family in
/// its first listed style, as when no query was typed.
#[trial]
fn enter_on_a_family_row_after_the_query_was_deleted_picks_its_first_style() {
    let (mut fx, seen) = rig(catalog_of(&[INTER_REGULAR, INTER_SEMIBOLD]), vec![]);
    let field = fx.by_label("Font family").expect("the family field");
    fx.click(&field);
    fx.settle();
    fx.type_text("Int");
    fx.settle();
    for _ in 0..3 {
        fx.key(Key::Backspace, Modifiers::NONE);
    }
    fx.settle();
    assert!(fx.by_label("Inter").is_some(), "the list stays open on every family");
    fx.key(Key::Enter, Modifiers::NONE);
    fx.settle();
    assert_eq!(seen.borrow().picks, [("Inter".to_owned(), Some("Regular".to_owned()))], "an emptied query is no typed name");
}

/// The rows a typed query lists: Hack is listed only when the query does not narrow the list to Inter.
fn hack_listed(fx: &Fixture) -> bool {
    fx.by_label("Favorite Hack").is_some()
}

/// A click on a family's disclosure or star while a typed query filters the list keeps the query, the field's focus
/// and the narrowed list; a style row picked then picks that family and style.
#[trial]
fn a_typed_query_stays_while_a_family_opens_its_styles_or_takes_a_star() {
    let (mut fx, seen) = rig(catalog_of(&[INTER_REGULAR, INTER_SEMIBOLD, epaint_default_fonts::HACK_REGULAR]), vec![]);
    let field = fx.by_label("Font family").expect("the family field");
    fx.click(&field);
    fx.settle();
    fx.type_text("Int");
    fx.settle();
    assert!(!hack_listed(&fx), "the query narrows the list to Inter");

    let expand = fx.by_label("Expand Inter").expect("Inter's disclosure");
    fx.click(&expand);
    fx.settle();
    assert!(present(&fx, "SemiBold"), "the open family lists its styles");
    assert!(!hack_listed(&fx), "the list stays narrowed by the query");
    assert!(present(&fx, "Int"), "the field keeps the typed query");

    let star = fx.by_label("Favorite Inter").expect("Inter's star");
    fx.click(&star);
    fx.settle();
    assert!(!hack_listed(&fx), "a star keeps the query too");
    assert!(present(&fx, "SemiBold"), "and the open family");

    // Typing goes on in the field: the focus stayed there.
    fx.type_text("e");
    fx.settle();
    assert!(present(&fx, "Inte"), "the field takes the next letter");
    assert!(seen.borrow().picks.is_empty(), "nothing is picked yet");

    let style = fx.by_label("SemiBold").expect("the style row");
    fx.click(&style);
    fx.settle();
    assert_eq!(seen.borrow().picks, [("Inter".to_owned(), Some("SemiBold".to_owned()))], "the style row picks family and style");
    assert!(!present(&fx, "SemiBold"), "the list closed");
}

/// A typed query that names a family whole stays as typed through a click on its disclosure: the caret stays at its
/// end, so Backspace takes one letter and the query still narrows the list.
#[trial]
fn a_whole_family_name_typed_keeps_its_caret_through_a_disclosure_click() {
    let (mut fx, _) = rig(catalog_of(&[INTER_REGULAR, INTER_SEMIBOLD, epaint_default_fonts::HACK_REGULAR]), vec![]);
    let field = fx.by_label("Font family").expect("the family field");
    fx.click(&field);
    fx.settle();
    fx.type_text("Inter");
    fx.settle();
    let expand = fx.by_label("Expand Inter").expect("Inter's disclosure");
    fx.click(&expand);
    fx.settle();
    fx.key(Key::Backspace, Modifiers::NONE);
    fx.settle();
    assert!(present(&fx, "Inte"), "Backspace takes the last letter of the query");
    assert!(!hack_listed(&fx), "the query still narrows the list");
}

/// A row of the family the field already shows, picked over a typed query, closes the list and puts the family's name
/// back in the field.
#[trial]
fn picking_the_current_family_over_a_query_shows_its_name_again() {
    let (mut fx, seen) = rig(catalog_of(&[INTER_REGULAR, epaint_default_fonts::HACK_REGULAR]), vec![]);
    seen.borrow_mut().family = "Inter".to_owned();
    fx.settle();
    let field = fx.by_label("Font family").expect("the family field");
    fx.click(&field);
    fx.settle();
    fx.type_text("Int");
    fx.settle();
    let star = fx.by_label("Favorite Inter").expect("Inter's star");
    fx.click(&star);
    fx.settle();
    let inter = fx.by_label("Inter").expect("the Inter row");
    fx.click(&inter);
    fx.settle();
    assert!(fx.by_label("Favorite Inter").is_none(), "the list closed");
    assert!(!present(&fx, "Int"), "the query is gone from the field");
    assert!(present(&fx, "Inter"), "the field shows the family again");
}

/// A style row of another family picked over a typed query, in a field that shows a mixed selection or one other
/// family, closes the list and shows the picked family's name in place of the query.
#[trial]
fn picking_another_family_over_a_query_shows_its_name() {
    for mixed in [true, false] {
        let catalog = catalog_of(&[INTER_REGULAR, INTER_SEMIBOLD, epaint_default_fonts::HACK_REGULAR]);
        let mut family = if mixed { craft_behavior::Mixed::<String>::Mixed } else { craft_behavior::Mixed::Same("Hack".to_owned()) };
        let mut fx = Fixture::new(move |ui| {
            FontPicker::new("Font family", Bind::bound_mixed(&mut family), &catalog).show(ui);
        });
        fx.in_room(Room::Window);
        fx.settle();
        let field = fx.by_label("Font family").expect("the family field");
        fx.click(&field);
        fx.settle();
        fx.type_text("Int");
        fx.settle();
        let expand = fx.by_label("Expand Inter").expect("Inter's disclosure");
        fx.click(&expand);
        fx.settle();
        let style = fx.by_label("SemiBold").expect("the style row");
        fx.click(&style);
        fx.settle();
        assert!(!present(&fx, "SemiBold"), "the list closed (mixed: {mixed})");
        assert!(!present(&fx, "Int"), "the query is gone from the field (mixed: {mixed})");
        let field = fx.by_role(craft_ui::runtime::access::Role::COMBO_BOX).into_iter().next().expect("the family field");
        assert_eq!(fx.tree().value_of(field.node), Some("Inter"), "the field shows the picked family (mixed: {mixed})");
    }
}

/// A style row shows the sample in its own face: SemiBold's sample is wider than the regular face's at one size.
#[trial]
fn a_style_row_samples_the_text_in_its_own_face() {
    let (mut fx, _) = rig(catalog_of(&[INTER_REGULAR, INTER_SEMIBOLD]), vec![]);
    open(&mut fx);
    let inter = fx.by_label("Inter").expect("the Inter row");
    fx.access(AccessActionKind::Expand, &inter);
    fx.settle();
    let sample = fx.by_label("Inter SemiBold: Sample").expect("the style row has a sample");
    let family = fx.by_label("Inter: Sample").expect("the family row's sample");
    let ink = |rect: egui::Rect| {
        fx.texts().iter().find(|painted| painted.text == "Sample" && rect.contains(painted.rect.center())).map(|painted| painted.rect)
    };
    let (bold, regular) = (ink(sample.rect).expect("SemiBold's sample is painted"), ink(family.rect).expect("Inter's sample is painted"));
    assert!((bold.height() - regular.height()).abs() < 0.5, "both samples are set at one size: {bold:?} {regular:?}");
    assert!(bold.width() > regular.width(), "the style's sample is drawn in the heavier face: {bold:?} {regular:?}");
}

/// The lead on a style row previews its family in that style; back on the family row the preview has no style.
#[trial]
fn a_style_row_under_the_pointer_previews_its_style() {
    let (mut fx, seen) = rig(catalog_of(&[INTER_REGULAR, INTER_SEMIBOLD]), vec![]);
    open(&mut fx);
    let inter = fx.by_label("Inter").expect("the Inter row");
    fx.access(AccessActionKind::Expand, &inter);
    fx.settle();
    let style = fx.by_label("SemiBold").expect("the style row");
    fx.frame(vec![Event::PointerMoved(style.center())]);
    fx.settle();
    assert_eq!(seen.borrow().preview.as_deref(), Some("Inter"), "the style row previews its family");
    assert_eq!(seen.borrow().preview_style.as_deref(), Some("SemiBold"), "in the hovered style");

    let inter = fx.by_label("Inter").expect("the Inter row");
    fx.frame(vec![Event::PointerMoved(inter.center())]);
    fx.settle();
    assert_eq!(seen.borrow().preview.as_deref(), Some("Inter"));
    assert_eq!(seen.borrow().preview_style, None, "the family row previews no style of its own");
}

#[trial]
fn a_served_family_lists_without_a_sample_and_is_reported_rested_once() {
    let (mut fx, seen) = rig(catalog_of(&[INTER_REGULAR]), vec!["Gotham".to_owned()]);
    open(&mut fx);
    assert!(present(&fx, "Gotham"), "the served family lists");
    assert!(present(&fx, "Not installed"), "with the served mark");

    // The pointer rests on Inter: reported after the rest delay.
    let inter = fx.by_label("Inter").expect("the Inter row");
    fx.frame(vec![Event::PointerMoved(inter.center())]);
    fx.advance(1.0);
    fx.settle();
    assert_eq!(seen.borrow().rested, ["Inter"]);

    // A key moves the lead and reports at once; a family already reported stays reported.
    fx.key(Key::ArrowUp, Modifiers::NONE);
    fx.key(Key::ArrowDown, Modifiers::NONE);
    fx.key(Key::ArrowUp, Modifiers::NONE);
    assert_eq!(seen.borrow().rested, ["Inter", "Gotham"]);
}

/// Duplicate served and favorite names keep one row per family, in the same ranking order.
#[trial]
fn duplicate_served_names_keep_one_row_and_its_favorite() {
    let mut settings = FontPickerSettings::default();
    settings.favorites = vec!["Inter".into(), "Gotham".into(), "Gotham".into()];
    let served: Vec<_> = ["Inter", "Gotham", "Gotham", "Zulu"].into_iter().map(str::to_owned).collect();
    for only_favorites in [false, true] {
        let mut filters = FontFilters::default();
        filters.favorites = only_favorites;
        let (mut fx, _) = rig_with(catalog_of(&[INTER_REGULAR]), served.clone(), settings.clone(), Some(filters));
        open(&mut fx);
        let expected = if only_favorites { &["Gotham", "Inter"][..] } else { &["Gotham", "Inter", "Zulu"][..] };
        // A row's name is also on nodes inside the row, so only the row nodes count.
        let rows = fx.by_role(craft_ui::runtime::access::Role::TREE_ITEM);
        let names: Vec<_> = rows.iter().filter_map(|row| fx.tree().name_of(row.node)).collect();
        assert_eq!(names, expected, "one row for each shown family, in alphabetical order");
        assert!(rows.windows(2).all(|pair| pair[0].rect.top() < pair[1].rect.top()), "the rows stand in that order on screen");
        // Inter is installed as well as served, and its installed row is the one that lists.
        for (row, name) in rows.iter().zip(expected) {
            let marked = fx.texts().iter().any(|painted| row.rect.contains_rect(painted.rect) && painted.text == "Not installed");
            assert_eq!(marked, *name != "Inter", "the served mark in the row of {name}");
        }
        for name in expected {
            let star = fx.by_label(&format!("Favorite {name}")).expect("the row's star");
            let starred = craft_behavior::Mixed::Same(*name != "Zulu");
            assert_eq!(fx.tree().toggled_of(star.node), Some(starred), "the star of {name}");
        }
    }
}

#[trial]
fn similar_fonts_put_the_reference_family_first_and_leave_the_list_alone_without_a_reference() {
    let catalog = catalog_of(&[epaint_default_fonts::HACK_REGULAR, epaint_default_fonts::UBUNTU_LIGHT, INTER_REGULAR]);
    let mut similar = FontFilters::default();
    similar.similar = Some("Inter".to_owned());
    let infos = FamilyInfos::of(&catalog);
    let rows = family_rows(&catalog, &infos, "", None, &similar, &[], "en");
    let names: Vec<&str> = rows.iter().map(|row| row.family.as_str()).collect();
    assert_eq!(names.first(), Some(&"Inter"), "the reference family first, though it is not first by name");
    assert!(rows.len() <= SIMILAR_COUNT);

    // A reference family the catalog lacks has no traits: the list stays as unfiltered.
    let unfiltered = family_rows(&catalog, &infos, "", None, &FontFilters::default(), &[], "en");
    similar.similar = Some("Missing".to_owned());
    assert_eq!(family_rows(&catalog, &infos, "", None, &similar, &[], "en"), unfiltered);
}

#[trial]
fn the_row_under_the_pointer_is_proposed_as_the_preview_until_the_pointer_leaves_or_the_list_closes() {
    let (mut fx, seen) = rig(catalog_of(&[INTER_REGULAR, epaint_default_fonts::HACK_REGULAR]), vec![]);
    assert_eq!(seen.borrow().preview, None, "a closed list previews nothing");
    open(&mut fx);
    let hack = fx.by_label("Hack").expect("the Hack row");
    fx.frame(vec![Event::PointerMoved(hack.center())]);
    fx.settle();
    assert_eq!(seen.borrow().preview.as_deref(), Some("Hack"), "the hovered row previews its family");
    assert!(seen.borrow().picks.is_empty(), "a hover picks nothing");
    assert_ne!(seen.borrow().family, "Hack", "a preview leaves the value");

    fx.frame(vec![Event::PointerGone]);
    fx.settle();
    assert_eq!(seen.borrow().preview, None, "the preview ends when the pointer leaves the rows");
    let hack = fx.by_label("Hack").expect("the Hack row");
    fx.frame(vec![Event::PointerMoved(hack.center())]);
    fx.settle();
    assert_eq!(seen.borrow().preview.as_deref(), Some("Hack"), "the pointer back on the row previews it again");

    fx.key(Key::Escape, Modifiers::NONE);
    fx.settle();
    assert_eq!(seen.borrow().preview, None, "a list closed without a pick cancels the preview");
}

#[trial]
fn a_preview_over_a_typed_query_keeps_the_query_and_the_list() {
    let (mut fx, seen) = rig(catalog_of(&[INTER_REGULAR, epaint_default_fonts::HACK_REGULAR]), vec![]);
    let field = fx.by_label("Font family").expect("the family field");
    fx.click(&field);
    fx.settle();
    fx.type_text("Ha");
    fx.settle();
    let hack = fx.by_label("Hack").expect("the typed query lists Hack");
    fx.frame(vec![Event::PointerMoved(hack.center())]);
    fx.settle();
    assert_eq!(seen.borrow().preview.as_deref(), Some("Hack"), "the hovered row previews its family");
    assert!(present(&fx, "Ha"), "the field keeps the typed query while the row previews");
    assert!(fx.by_label("Hack").is_some(), "the list stays open on the query");

    fx.frame(vec![Event::PointerGone]);
    fx.settle();
    assert_eq!(seen.borrow().preview, None, "leaving the rows ends the preview");
    assert!(fx.by_label("Hack").is_some(), "the list stays open after the preview ends");
    assert!(present(&fx, "Ha"), "and the query stays");
}

#[trial]
fn a_host_row_pick_reports_its_key_and_leaves_the_family() {
    let host = || {
        vec![vec![
            HostFontRow::face("document", "Document Sans", None),
            HostFontRow::notice("Subset fonts can't take new text"),
            HostFontRow::action("load", "Load font file"),
        ]]
    };
    let (mut fx, seen) = rig_with_host(catalog_of(&[INTER_REGULAR]), vec![], host(), None);
    open(&mut fx);
    let load = fx.by_label("Load font file").expect("the action row");
    fx.click(&load);
    fx.settle();
    assert_eq!(seen.borrow().host_picks, ["load"], "the action row reports its key");
    assert_eq!(seen.borrow().family, "", "a host pick writes no family");
    assert!(seen.borrow().picks.is_empty(), "a host pick is no family pick and no recent family");
    assert!(fx.by_label("Load font file").is_none(), "the list closed");

    open(&mut fx);
    let face = fx.by_label("Document Sans").expect("the face row");
    fx.click(&face);
    fx.settle();
    assert_eq!(seen.borrow().host_picks, ["load", "document"], "the face row reports its key");
    assert_eq!(seen.borrow().family, "", "a host face writes no family");
    assert!(seen.borrow().picks.is_empty(), "a host face is no family pick");

    // The closed field shows the host face; ArrowDown steps over the notice to the action row.
    let (mut fx, seen) = rig_with_host(catalog_of(&[INTER_REGULAR]), vec![], host(), Some("document".to_owned()));
    fx.key(Key::Tab, Modifiers::NONE);
    fx.key(Key::ArrowDown, Modifiers::NONE);
    fx.settle();
    assert_eq!(seen.borrow().host_picks, ["load"], "the arrow skips the notice");
    assert!(seen.borrow().picks.is_empty(), "and picks no family");
    assert_eq!(seen.borrow().family, "");
}

#[trial]
fn a_click_on_the_focused_closed_field_selects_the_name_so_typing_replaces_it() {
    let (mut fx, seen) = rig(catalog_of(&[INTER_REGULAR, epaint_default_fonts::HACK_REGULAR]), vec![]);
    for family in ["Inter", "Hack"] {
        let field = fx.by_label("Font family").expect("the family field");
        fx.click(&field);
        fx.settle();
        fx.type_text(family);
        fx.settle();
        fx.key(Key::Enter, Modifiers::NONE);
        fx.settle();
        assert_eq!(seen.borrow().picks.last().map(|(picked, _)| picked.as_str()), Some(family), "the typed name is picked");
    }
}

fn three_faces() -> Arc<Catalog> {
    catalog_of(&[epaint_default_fonts::HACK_REGULAR, epaint_default_fonts::UBUNTU_LIGHT, INTER_REGULAR])
}

/// The families of `catalog` in list order under `filters` and `sets`.
fn listed(catalog: &Arc<Catalog>, filters: &FontFilters, sets: &[FamilySet<'_>]) -> Vec<String> {
    family_rows(catalog, &FamilyInfos::of(catalog), "", None, filters, sets, "en").into_iter().map(|row| row.family).collect()
}

/// Focuses the field and rests the pointer on it, so the wheel turns over the closed field.
fn aim_at_field(fx: &mut Fixture) {
    let field = fx.by_label("Font family").expect("the family field");
    fx.key(Key::Tab, Modifiers::NONE);
    fx.frame(vec![moved(field.center())]);
}

#[trial]
fn the_closed_fields_wheel_steps_one_family_per_line_through_the_filtered_order_and_commits_one_gesture() {
    let all = listed(&three_faces(), &FontFilters::default(), &[]);
    assert_eq!(all.len(), 3);

    let (mut fx, seen) = rig(three_faces(), vec![]);
    seen.borrow_mut().family = all[0].clone();
    aim_at_field(&mut fx);
    fx.frame(vec![wheel_lines(-1.0), wheel_lines(1.0)]);
    fx.advance(GESTURE_GAP * 2.0).idle(3);
    assert_eq!(seen.borrow().family, all[0], "opposite notches in one pass step nothing");
    assert!(seen.borrow().picks.is_empty());

    fx.frame(vec![wheel_lines(-2.0)]);
    assert_eq!(seen.borrow().family, all[2], "two lines step two families");
    assert!(seen.borrow().picks.is_empty(), "nothing is picked while the wheel turns");
    fx.advance(GESTURE_GAP * 2.0).idle(3);
    assert_eq!(seen.borrow().picks, [(all[2].clone(), None)], "the run's end picks once");

    let mut settings = FontPickerSettings::default();
    settings.favorites = vec![all[0].clone(), all[2].clone()];
    let mut favorites = FontFilters::default();
    favorites.favorites = true;
    let (mut fx, seen) = rig_with(three_faces(), vec![], settings, Some(favorites));
    seen.borrow_mut().family = all[0].clone();
    aim_at_field(&mut fx);
    fx.frame(vec![wheel_lines(-1.0)]);
    assert_eq!(seen.borrow().family, all[2], "a line steps over the family the favorites filter hides");
    fx.advance(GESTURE_GAP * 2.0).idle(3);
    assert_eq!(seen.borrow().picks, [(all[2].clone(), None)]);
}

/// The wheel over the closed field steps one family a whole notch: part notches of lines or points add up across a
/// gesture's shares, and the part a gesture leaves goes with it.
#[trial]
fn part_notches_over_the_closed_field_add_up_to_one_family() {
    let all = listed(&three_faces(), &FontFilters::default(), &[]);
    // A quarter of a line, and a quarter of the 40 points of a notch.
    for quarter in [wheel_lines(-0.25), trackpad(-10.0)] {
        let (mut fx, seen) = rig(three_faces(), vec![]);
        seen.borrow_mut().family = all[0].clone();
        aim_at_field(&mut fx);
        for _ in 0..3 {
            fx.frame(vec![quarter.clone()]);
        }
        assert_eq!(seen.borrow().family, all[0], "part of a notch steps nothing: {quarter:?}");
        fx.frame(vec![quarter.clone()]);
        assert_eq!(seen.borrow().family, all[1], "four quarters step one family: {quarter:?}");
        fx.frame(vec![quarter.clone()]);
        fx.advance(GESTURE_GAP * 2.0).idle(3);
        for _ in 0..3 {
            fx.frame(vec![quarter.clone()]);
        }
        fx.advance(GESTURE_GAP * 2.0).idle(3);
        assert_eq!(seen.borrow().family, all[1], "a new gesture starts without the last one's part: {quarter:?}");
        assert_eq!(seen.borrow().picks, [(all[1].clone(), None)], "only the whole notch picks: {quarter:?}");
    }
}

/// A gesture that begins with part of a notch, in the pass that ends the one before, commits that one, and the notch
/// it completes later is an edit of its own.
#[trial]
fn a_gesture_that_begins_with_part_of_a_notch_commits_the_one_before() {
    let all = listed(&three_faces(), &FontFilters::default(), &[]);
    let (mut fx, seen) = rig(three_faces(), vec![]);
    seen.borrow_mut().family = all[0].clone();
    aim_at_field(&mut fx);
    fx.frame(vec![wheel_lines(-1.0)]);
    assert_eq!(seen.borrow().family, all[1]);
    assert!(seen.borrow().picks.is_empty(), "the first gesture is open");

    fx.advance(GESTURE_GAP * 2.0);
    fx.frame(vec![wheel_lines(-0.5)]);
    assert_eq!(seen.borrow().family, all[1], "half a notch steps nothing");
    assert_eq!(seen.borrow().picks, [(all[1].clone(), None)], "and the first gesture is committed");
    fx.frame(vec![wheel_lines(-0.5)]);
    fx.advance(GESTURE_GAP * 2.0).idle(3);
    assert_eq!(seen.borrow().family, all[2], "the halves make one notch");
    assert_eq!(seen.borrow().picks, [(all[1].clone(), None), (all[2].clone(), None)], "each gesture picks once");
}

/// While the notch of an earlier gesture waits for font information, a gesture that begins with part of a notch in the
/// pass of an arrow ends that one before the arrow steps, so the notch and the arrow each pick a family.
#[trial]
fn an_arrow_beside_part_of_a_notch_keeps_the_waiting_gestures_pick() {
    let all = listed(&three_faces(), &FontFilters::default(), &[]);
    let mut filters = FontFilters::default();
    filters.script = Some(FontScript::Latin);
    let (mut fx, seen) = rig_with(three_faces(), vec![], FontPickerSettings::default(), Some(filters));
    let jobs = Arc::new(craft_host::ManualJobs::new());
    let host = craft_host::Host::builder(craft_host::AppInfo { id: "trial", name: "Trial", version: "0" }).jobs(jobs.clone()).build();
    fx.host(Arc::new(host));
    fx.settle();
    seen.borrow_mut().family = all[0].clone();
    aim_at_field(&mut fx);
    fx.frame(vec![wheel_lines(-1.0)]);
    assert!(jobs.waiting() > 0, "the notch waits for font information");

    fx.advance(GESTURE_GAP * 2.0);
    let arrow = |pressed| Event::Key { key: Key::ArrowDown, physical_key: Some(Key::ArrowDown), pressed, repeat: false, modifiers: Modifiers::NONE };
    fx.frame(vec![arrow(true), wheel_lines(-0.5)]);
    fx.frame(vec![arrow(false)]);
    assert_eq!(seen.borrow().family, all[0], "both wait");
    jobs.run_all();
    fx.settle();
    assert_eq!(seen.borrow().family, all[2], "the arrow steps on from the notch's family");
    assert_eq!(seen.borrow().picks, [(all[1].clone(), None), (all[2].clone(), None)], "the notch and the arrow each pick once");
}

/// The queue of steps that wait for font information is full when a gesture ends. The end is kept, so the gesture is
/// committed once the information is there, and a gesture that began with part of a notch meanwhile, in the pass of the
/// end or in a later one, picks a family of its own.
#[trial]
fn a_gesture_whose_end_finds_the_queue_full_is_an_edit_of_its_own() {
    for (ended_before, wheel_again) in [(true, false), (false, true), (true, true)] {
        let case = format!("ended before: {ended_before}, wheel again: {wheel_again}");
        let (all, mut fx, seen, jobs) = waiting_wheel_gesture(PAST_THE_QUEUE);
        fx.advance(GESTURE_GAP * 2.0);
        if ended_before {
            fx.idle(3);
        }
        if wheel_again {
            fx.frame(vec![wheel_lines(0.5)]);
        }
        assert_eq!(seen.borrow().family, all[0], "both wait ({case})");
        jobs.run_all();
        fx.settle();
        assert_eq!(seen.borrow().family, all[2], "the queued notches step to the last family ({case})");
        assert_eq!(seen.borrow().picks, [(all[2].clone(), None)], "and their gesture is committed ({case})");
        if wheel_again {
            fx.frame(vec![wheel_lines(0.5)]);
            fx.advance(GESTURE_GAP * 2.0).idle(3);
            assert_eq!(seen.borrow().family, all[1], "the halves make one notch ({case})");
            assert_eq!(seen.borrow().picks, [(all[2].clone(), None), (all[1].clone(), None)], "each gesture picks once ({case})");
        }
    }
}

/// The families of [`three_faces`], and a rig of them under a script filter whose font information waits in the jobs,
/// with the first family set and `notches` passes of a wheel gesture queued over the closed field.
fn waiting_wheel_gesture(notches: usize) -> (Vec<String>, Fixture, Rc<RefCell<Seen>>, Arc<craft_host::ManualJobs>) {
    let all = listed(&three_faces(), &FontFilters::default(), &[]);
    let mut filters = FontFilters::default();
    filters.script = Some(FontScript::Latin);
    let (mut fx, seen) = rig_with(three_faces(), vec![], FontPickerSettings::default(), Some(filters));
    let jobs = Arc::new(craft_host::ManualJobs::new());
    let host = craft_host::Host::builder(craft_host::AppInfo { id: "trial", name: "Trial", version: "0" }).jobs(jobs.clone()).build();
    fx.host(Arc::new(host));
    fx.settle();
    seen.borrow_mut().family = all[0].clone();
    aim_at_field(&mut fx);
    for _ in 0..notches {
        fx.frame(vec![wheel_lines(-1.0)]);
    }
    assert!(jobs.waiting() > 0, "the notches wait for font information");
    assert_eq!(seen.borrow().family, all[0], "nothing steps meanwhile");
    (all, fx, seen, jobs)
}

/// More passes of input than the closed field's queue holds.
const PAST_THE_QUEUE: usize = 70;

/// A host replaces the family while an earlier gesture waits for font information and part of a notch of the next one
/// has turned: the rest of that gesture does not step from the replacement, whether it began in the pass that ended the
/// earlier one or later, and also when the queue was full.
#[trial]
fn a_host_family_change_discards_the_gesture_that_runs_behind_a_waiting_one() {
    for (notches, ended_before) in [(1, false), (1, true), (PAST_THE_QUEUE, false), (PAST_THE_QUEUE, true)] {
        let case = format!("{notches} notches, ended before: {ended_before}");
        let (all, mut fx, seen, jobs) = waiting_wheel_gesture(notches);
        fx.advance(GESTURE_GAP * 2.0);
        if ended_before {
            fx.idle(3);
        }
        fx.frame(vec![wheel_lines(0.5)]);
        seen.borrow_mut().family = all[1].clone();
        fx.frame(Vec::new());
        jobs.run_all();
        fx.settle();
        fx.frame(vec![wheel_lines(0.5)]);
        fx.advance(GESTURE_GAP * 2.0).idle(3);
        assert_eq!(seen.borrow().family, all[1], "the host's family stays ({case})");
        assert!(seen.borrow().picks.is_empty(), "nothing is picked ({case}): {:?}", seen.borrow().picks);

        fx.frame(vec![wheel_lines(1.0)]);
        fx.advance(GESTURE_GAP * 2.0).idle(3);
        assert_eq!(seen.borrow().picks, [(all[0].clone(), None)], "the next gesture steps from it ({case})");
    }
}

/// A host replaces the family while a gesture has stepped nothing yet, with half a notch turned or a notch past the first
/// family: the rest of the gesture does not step from the replacement, and the next gesture does.
#[trial]
fn a_host_family_change_discards_the_rest_of_a_gesture_that_stepped_nothing() {
    let all = listed(&three_faces(), &FontFilters::default(), &[]);
    for (turn, idle) in [(-0.5, 0), (-0.5, 2), (1.0, 0), (1.0, 2)] {
        let case = format!("{turn} lines, {idle} idle frames");
        let (mut fx, seen) = rig(three_faces(), vec![]);
        seen.borrow_mut().family = all[0].clone();
        aim_at_field(&mut fx);
        fx.frame(vec![wheel_lines(turn)]);
        fx.idle(idle);
        assert_eq!(seen.borrow().family, all[0], "nothing steps ({case})");
        seen.borrow_mut().family = all[1].clone();
        fx.frame(vec![wheel_lines(turn)]);
        fx.advance(GESTURE_GAP * 2.0).idle(3);
        assert_eq!(seen.borrow().family, all[1], "the host's family stays ({case})");
        assert!(seen.borrow().picks.is_empty(), "nothing is picked ({case}): {:?}", seen.borrow().picks);

        fx.frame(vec![wheel_lines(-1.0)]);
        fx.advance(GESTURE_GAP * 2.0).idle(3);
        assert_eq!(seen.borrow().picks, [(all[2].clone(), None)], "the next gesture steps from it ({case})");
    }
}

/// The list opens and closes while a gesture runs, which drops the gesture's queued notch. An arrow then waits for font
/// information, and the host replaces the family: neither the arrow nor the rest of the gesture steps from it.
#[trial]
fn a_gesture_that_outlives_its_dropped_steps_is_discarded_by_a_host_family_change() {
    let (all, mut fx, seen, jobs) = waiting_wheel_gesture(1);
    fx.frame(vec![wheel_lines(-0.5)]);
    fx.key(Key::ArrowDown, Modifiers::ALT);
    fx.key(Key::Escape, Modifiers::NONE);
    fx.key(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(seen.borrow().family, all[0], "the arrow waits");
    seen.borrow_mut().family = all[1].clone();
    fx.frame(vec![wheel_lines(-0.5)]);
    jobs.run_all();
    fx.settle();
    fx.advance(GESTURE_GAP * 2.0).idle(3);
    assert_eq!(seen.borrow().family, all[1], "the host's family stays");
    assert!(seen.borrow().picks.is_empty(), "nothing is picked: {:?}", seen.borrow().picks);
}

/// The host replaces the family under the open list while a gesture with half a notch turned goes on: the other half, over
/// the field closed again, steps nothing.
#[trial]
fn a_host_family_change_under_the_open_list_discards_the_rest_of_the_gesture() {
    let all = listed(&three_faces(), &FontFilters::default(), &[]);
    let (mut fx, seen) = rig(three_faces(), vec![]);
    seen.borrow_mut().family = all[0].clone();
    aim_at_field(&mut fx);
    fx.frame(vec![wheel_lines(-0.5)]);
    fx.key(Key::ArrowDown, Modifiers::ALT);
    seen.borrow_mut().family = all[1].clone();
    fx.idle(1);
    fx.key(Key::Escape, Modifiers::NONE);
    fx.frame(vec![wheel_lines(-0.5)]);
    fx.advance(GESTURE_GAP * 2.0).idle(3);
    assert_eq!(seen.borrow().family, all[1], "the host's family stays");
    assert!(seen.borrow().picks.is_empty(), "nothing is picked: {:?}", seen.borrow().picks);
}

/// The host replaces the family in the pass that opens the list, and the wheel gesture that ran ends under the open list.
/// The next gesture, over the closed field, steps from the replacement.
#[trial]
fn a_discarded_gesture_that_ends_under_the_open_list_leaves_the_next_one_alone() {
    let all = listed(&three_faces(), &FontFilters::default(), &[]);
    let (mut fx, seen) = rig(three_faces(), vec![]);
    seen.borrow_mut().family = all[0].clone();
    aim_at_field(&mut fx);
    fx.frame(vec![wheel_lines(-0.5)]);
    seen.borrow_mut().family = all[1].clone();
    fx.key(Key::ArrowDown, Modifiers::ALT);
    fx.advance(GESTURE_GAP * 2.0).idle(3);
    fx.key(Key::Escape, Modifiers::NONE);
    fx.settle();
    assert_eq!(seen.borrow().family, all[1], "the host's family stays");
    fx.frame(vec![wheel_lines(-1.0)]);
    fx.advance(GESTURE_GAP * 2.0).idle(3);
    assert_eq!(seen.borrow().picks, [(all[2].clone(), None)], "the next gesture steps from it");
}

/// A gesture that the device cancels while it waits takes back its own notches only: the one before it, which its start
/// ended, is still committed, also when the queue was full.
#[trial]
fn a_canceled_waiting_gesture_leaves_the_one_before_it_committed() {
    for (notches, reached) in [(1, 1), (PAST_THE_QUEUE, 2)] {
        let (all, mut fx, seen, jobs) = waiting_wheel_gesture(notches);
        fx.advance(GESTURE_GAP * 2.0);
        fx.frame(vec![wheel_lines(1.0)]);
        fx.frame(vec![Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::Vec2::ZERO,
            phase: egui::TouchPhase::Cancel,
            modifiers: Modifiers::NONE,
            source: egui::MouseWheelSource::Wheel,
        }]);
        jobs.run_all();
        fx.settle();
        assert_eq!(seen.borrow().family, all[reached], "the canceled notch steps nothing ({notches} notches)");
        assert_eq!(seen.borrow().picks, [(all[reached].clone(), None)], "the first gesture is committed ({notches} notches)");
    }
}

/// Escape during a wheel run over the closed field puts the family back, and the notches left in that wheel gesture
/// neither step a family nor reach a host row; the next gesture does.
#[trial]
fn after_escape_the_rest_of_a_wheel_gesture_reaches_no_family_and_no_host_row() {
    let all = listed(&three_faces(), &FontFilters::default(), &[]);
    let host = vec![vec![HostFontRow::action("load", "Load font file")]];
    let (mut fx, seen) = rig_with_host(three_faces(), vec![], host, None);
    seen.borrow_mut().family = all[0].clone();
    aim_at_field(&mut fx);
    fx.frame(vec![wheel_lines(-1.0)]);
    assert_eq!(seen.borrow().family, all[1], "the notch steps the family");
    fx.key(Key::Escape, Modifiers::NONE);
    assert_eq!(seen.borrow().family, all[0], "Escape puts the family back");
    fx.frame(vec![wheel_lines(1.0)]);
    fx.frame(vec![wheel_lines(-1.0)]);
    fx.advance(GESTURE_GAP * 2.0).idle(3);
    assert_eq!(seen.borrow().family, all[0], "the rest of the gesture steps no family");
    assert!(seen.borrow().host_picks.is_empty(), "and runs no host row: {:?}", seen.borrow().host_picks);
    assert!(seen.borrow().picks.is_empty(), "nothing is picked: {:?}", seen.borrow().picks);

    fx.frame(vec![wheel_lines(1.0)]);
    fx.advance(GESTURE_GAP * 2.0).idle(3);
    assert_eq!(seen.borrow().host_picks, ["load"], "the next gesture reaches the host row");
}

/// A device that cancels the wheel gesture Escape ended, in the pass of a backward notch, hands the picker a `Cancel`
/// share that still counts the gesture's end; the notch folded into it does not reach the host row.
#[trial]
fn after_escape_a_cancel_share_of_the_wheel_gesture_reaches_no_host_row() {
    let cancel = Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: egui::Vec2::ZERO,
        phase: egui::TouchPhase::Cancel,
        modifiers: Modifiers::NONE,
        source: egui::MouseWheelSource::Wheel,
    };
    let all = listed(&three_faces(), &FontFilters::default(), &[]);
    let host = vec![vec![HostFontRow::action("load", "Load font file")]];
    let (mut fx, seen) = rig_with_host(three_faces(), vec![], host, None);
    seen.borrow_mut().family = all[0].clone();
    aim_at_field(&mut fx);
    fx.frame(vec![wheel_lines(-1.0)]);
    assert_eq!(seen.borrow().family, all[1], "the notch steps the family");
    fx.key(Key::Escape, Modifiers::NONE);
    assert_eq!(seen.borrow().family, all[0], "Escape puts the family back");
    fx.frame(vec![wheel_lines(1.0), cancel]);
    fx.advance(GESTURE_GAP * 2.0).idle(3);
    assert_eq!(seen.borrow().family, all[0], "the canceled gesture steps no family");
    assert!(seen.borrow().host_picks.is_empty(), "and runs no host row: {:?}", seen.borrow().host_picks);
    assert!(seen.borrow().picks.is_empty(), "nothing is picked: {:?}", seen.borrow().picks);

    fx.frame(vec![wheel_lines(1.0)]);
    fx.advance(GESTURE_GAP * 2.0).idle(3);
    assert_eq!(seen.borrow().host_picks, ["load"], "the next gesture reaches the host row");
}

/// A huge or non-finite wheel delta takes at most one pass over the stops. The step counter fails the test on the
/// first step past the last stop, so a walk that would run on stops there.
#[trial]
fn a_huge_or_non_finite_wheel_delta_takes_at_most_one_pass_over_the_stops() {
    let len = 3;
    let cases = [
        (1e30, Some(0)),
        (-1e30, Some(2)),
        (f64::MAX, Some(0)),
        (-3.0, Some(2)),
        (1.4, Some(0)),
        (f64::INFINITY, Some(1)),
        (f64::NEG_INFINITY, Some(1)),
        (f64::NAN, Some(1)),
    ];
    for (along, reached) in cases {
        let mut steps = 0;
        let stop = craft_font_manager::picker::wheel_walk(len, Some(1), along, |stop, forward| {
            steps += 1;
            assert!(steps <= len, "a delta of {along} took more than one pass over {len} stops");
            stop.map(|at: usize| if forward { (at + 1).min(len - 1) } else { at.saturating_sub(1) })
        });
        assert_eq!(stop, reached, "a delta of {along}");
    }
}

#[trial]
fn an_arrow_and_an_opposite_wheel_notch_in_one_pass_stay_two_edits() {
    let all = listed(&three_faces(), &FontFilters::default(), &[]);
    let (mut fx, seen) = rig(three_faces(), vec![]);
    seen.borrow_mut().family = all[0].clone();
    aim_at_field(&mut fx);
    let down = Event::Key { key: Key::ArrowDown, physical_key: Some(Key::ArrowDown), pressed: true, repeat: false, modifiers: Modifiers::NONE };
    let up = Event::Key { key: Key::ArrowDown, physical_key: Some(Key::ArrowDown), pressed: false, repeat: false, modifiers: Modifiers::NONE };
    fx.frame(vec![down, wheel_lines(1.0)]);
    fx.frame(vec![up]);
    fx.advance(GESTURE_GAP * 2.0).idle(3);
    assert_eq!(seen.borrow().family, all[0], "the wheel steps back to the start");
    assert_eq!(seen.borrow().picks, [(all[1].clone(), None), (all[0].clone(), None)], "the arrow and the wheel each pick once");
}

#[trial]
fn a_deferred_wheel_notch_replays_before_the_next_arrow() {
    let all = listed(&three_faces(), &FontFilters::default(), &[]);
    for replay_on_idle in [false, true] {
        let (mut fx, seen) = rig(three_faces(), vec![]);
        seen.borrow_mut().family = all[0].clone();
        aim_at_field(&mut fx);
        let down = Event::Key { key: Key::ArrowDown, physical_key: Some(Key::ArrowDown), pressed: true, repeat: false, modifiers: Modifiers::NONE };
        let up = Event::Key { key: Key::ArrowDown, physical_key: Some(Key::ArrowDown), pressed: false, repeat: false, modifiers: Modifiers::NONE };
        fx.frame(vec![down.clone(), wheel_lines(1.0)]);
        assert_eq!(seen.borrow().family, all[1], "the first arrow steps forward");
        if replay_on_idle {
            fx.frame(vec![]);
            assert_eq!(seen.borrow().family, all[0], "the idle frame replays the deferred wheel notch");
            assert_eq!(seen.borrow().picks, [(all[1].clone(), None)], "the wheel run stays open on the idle frame");
        }
        fx.frame(vec![up.clone(), down]);
        assert_eq!(seen.borrow().family, all[0], "the deferred wheel steps back before the next arrow");
        fx.frame(vec![up]);
        fx.advance(GESTURE_GAP * 2.0).idle(3);
        assert_eq!(seen.borrow().family, all[1], "the second arrow steps forward again");
        assert_eq!(
            seen.borrow().picks,
            [(all[1].clone(), None), (all[0].clone(), None), (all[1].clone(), None)],
            "the arrows and the deferred wheel each pick once"
        );
    }
}

#[trial]
fn queued_arrows_survive_a_wheel_commit_that_clears_the_host_row() {
    let catalog = three_faces();
    let all = listed(&catalog, &FontFilters::default(), &[]);
    let jobs = Arc::new(craft_host::ManualJobs::new());
    let filters = Rc::new(RefCell::new(FontFilters::default()));
    let filtered = Rc::clone(&filters);
    let seen = Rc::new(RefCell::new(Seen::default()));
    let shown = Rc::clone(&seen);
    let mut current_host = Some("document".to_owned());
    let rows = [HostFontRow::face("document", "Document Sans", None)];
    let mut fx = Fixture::new(move |ui| {
        let mut seen = shown.borrow_mut();
        let mut filters = filtered.borrow_mut();
        let groups = [HostFontGroup::new(None, &rows)];
        let mut picker = FontPicker::new("Font family", Bind::bound(&mut seen.family), &catalog).filters(Bind::bound(&mut filters)).host(&groups);
        if let Some(key) = &current_host {
            picker = picker.current_host(key.clone());
        }
        let out = picker.show(ui);
        if let Some(family) = out.picked {
            current_host = None;
            seen.picks.push((family, out.picked_style));
        }
        seen.host_picks.extend(out.host_picked);
    });
    let host = craft_host::Host::builder(craft_host::AppInfo { id: "trial", name: "Trial", version: "0" }).jobs(jobs.clone()).build();
    fx.host(Arc::new(host));
    fx.in_room(Room::Window);
    fx.settle();
    aim_at_field(&mut fx);
    fx.frame(vec![wheel_lines(-1.0)]);
    assert_eq!(seen.borrow().family, all[0], "the wheel proposes the first family from the host row");
    assert!(seen.borrow().picks.is_empty(), "the wheel has not committed");

    filters.borrow_mut().script = Some(FontScript::Latin);
    fx.key(Key::ArrowDown, Modifiers::NONE);
    fx.key(Key::ArrowDown, Modifiers::NONE);
    assert!(jobs.waiting() > 0, "the arrows wait for font information");
    assert!(seen.borrow().picks.is_empty(), "the wheel stays open while the arrows wait");
    jobs.run_all();
    fx.settle();
    assert_eq!(seen.borrow().family, all[2], "both queued arrows advance after the host row clears");
    assert_eq!(seen.borrow().picks, [(all[0].clone(), None), (all[2].clone(), None)], "the wheel and queued arrows each commit once");
    assert!(seen.borrow().host_picks.is_empty(), "the queued arrows pick families");
}

#[trial]
fn a_host_family_change_discards_the_deferred_wheel_notch_after_an_arrow() {
    let all = listed(&three_faces(), &FontFilters::default(), &[]);
    let (mut fx, seen) = rig(three_faces(), vec![]);
    seen.borrow_mut().family = all[0].clone();
    aim_at_field(&mut fx);
    let down = Event::Key { key: Key::ArrowDown, physical_key: Some(Key::ArrowDown), pressed: true, repeat: false, modifiers: Modifiers::NONE };
    let up = Event::Key { key: Key::ArrowDown, physical_key: Some(Key::ArrowDown), pressed: false, repeat: false, modifiers: Modifiers::NONE };
    fx.frame(vec![down, wheel_lines(1.0)]);
    assert_eq!(seen.borrow().family, all[1], "the arrow steps forward before the wheel replays");
    seen.borrow_mut().family = all[2].clone();
    fx.frame(vec![up]);
    assert_eq!(seen.borrow().family, all[2], "the deferred wheel leaves the host's replacement family unchanged");
    fx.advance(GESTURE_GAP * 2.0).idle(3);
    assert_eq!(seen.borrow().family, all[2]);
    assert_eq!(seen.borrow().picks, [(all[1].clone(), None)], "only the arrow picks a family");
}

/// An arrow steps in the pass that turns the first half of a notch. The other half steps on from the arrow's family, but
/// not from a family the host replaced it with.
#[trial]
fn a_host_family_change_after_an_arrow_discards_the_rest_of_the_gesture() {
    let all = listed(&three_faces(), &FontFilters::default(), &[]);
    let arrow = |pressed| Event::Key { key: Key::ArrowDown, physical_key: Some(Key::ArrowDown), pressed, repeat: false, modifiers: Modifiers::NONE };
    for (replaced, idle) in [(false, 0), (false, 2), (true, 0), (true, 2)] {
        let case = format!("replaced: {replaced}, {idle} idle frames");
        let (mut fx, seen) = rig(three_faces(), vec![]);
        seen.borrow_mut().family = all[0].clone();
        aim_at_field(&mut fx);
        fx.frame(vec![arrow(true), wheel_lines(-0.5)]);
        assert_eq!(seen.borrow().family, all[1], "the arrow steps, half a notch does not ({case})");
        if replaced {
            seen.borrow_mut().family = all[0].clone();
        }
        fx.idle(idle);
        fx.frame(vec![arrow(false), wheel_lines(-0.5)]);
        fx.advance(GESTURE_GAP * 2.0).idle(3);
        let mut picks = vec![(all[1].clone(), None)];
        if replaced {
            assert_eq!(seen.borrow().family, all[0], "the host's family stays ({case})");
        } else {
            assert_eq!(seen.borrow().family, all[2], "the halves make one notch ({case})");
            picks.push((all[2].clone(), None));
        }
        assert_eq!(seen.borrow().picks, picks, "each edit picks once ({case})");
    }
}

#[trial]
fn a_script_filter_keeps_only_the_families_whose_face_covers_the_script() {
    let catalog = three_faces();
    let unfiltered = listed(&catalog, &FontFilters::default(), &[]);
    let with = |script: FontScript| {
        let mut filters = FontFilters::default();
        filters.script = Some(script);
        listed(&catalog, &filters, &[])
    };
    assert_eq!(with(FontScript::Latin), unfiltered, "every shipped face covers Latin");
    assert!(with(FontScript::Thai).is_empty(), "none covers Thai");
    assert!(with(FontScript::Japanese).is_empty(), "none covers Japanese");
}

/// A face named `family` in `style` at `weight`: only the tables the catalog reads, with an empty `glyf` so it counts
/// as drawable.
fn styled_face(family: &str, style: &str, weight: u16) -> Vec<u8> {
    classified_face(family, style, weight, [0; 10])
}

/// [`styled_face`] with the PANOSE digits `panose` in its `OS/2` table.
pub(crate) fn classified_face(family: &str, style: &str, weight: u16, panose: [u8; 10]) -> Vec<u8> {
    named_face(family, style, &format!("{}-{style}", family.replace(' ', "")), weight, panose)
}

/// [`classified_face`] with the PostScript name `postscript`, which tells apart two faces of one family and style.
pub(crate) fn named_face(family: &str, style: &str, postscript: &str, weight: u16, panose: [u8; 10]) -> Vec<u8> {
    translated_face(family, style, postscript, weight, panose, &[])
}

/// The language tags [`translated_face`] writes in a face's own list. Their language IDs count from 0x8000.
const OWN_TAGS: [&str; 6] = ["zh-Latn-TW", "mni-Beng-IN", "mni-Mtei-IN", "zh-Phag-CN", "no", "mni-Mtei-BD"];
const ZH_LATN_TW: u16 = 0x8000;
const MNI_BENG: u16 = 0x8001;
const MNI_MTEI: u16 = 0x8002;
const ZH_PHAG_CN: u16 = 0x8003;
const NO: u16 = 0x8004;
const MNI_MTEI_BD: u16 = 0x8005;

/// [`named_face`] with its family name in other languages too, each after its Windows language ID or the ID of one of
/// [`OWN_TAGS`].
fn translated_face(family: &str, style: &str, postscript: &str, weight: u16, panose: [u8; 10], translations: &[(u16, &str)]) -> Vec<u8> {
    use write_fonts::tables::name::{LangTagRecord, Name, NameRecord};
    use write_fonts::types::NameId;

    let mut records = vec![
        NameRecord::new(3, 1, 0x409, NameId::new(1), family.to_owned().into()),
        NameRecord::new(3, 1, 0x409, NameId::new(2), style.to_owned().into()),
        NameRecord::new(3, 1, 0x409, NameId::new(4), format!("{family} {style}").into()),
        NameRecord::new(3, 1, 0x409, NameId::new(6), postscript.to_owned().into()),
    ];
    records.extend(translations.iter().map(|&(language, name)| NameRecord::new(3, 1, language, NameId::new(1), name.to_owned().into())));
    records.sort_by_key(|r| (r.platform_id, r.encoding_id, r.language_id, r.name_id));
    let mut name = Name::new(records);
    if translations.iter().any(|&(language, _)| language >= 0x8000) {
        name.lang_tag_record = Some(OWN_TAGS.iter().map(|tag| LangTagRecord::new((*tag).to_owned().into())).collect());
    }
    face_of(write_fonts::dump_table(&name).expect("name"), weight, panose)
}

/// A face without letters that has this naming table.
fn face_of(names: Vec<u8>, weight: u16, panose: [u8; 10]) -> Vec<u8> {
    use write_fonts::FontBuilder;
    use write_fonts::tables::head::Head;
    use write_fonts::tables::maxp::Maxp;
    use write_fonts::tables::os2::Os2;
    use write_fonts::types::Tag;

    let mut builder = FontBuilder::new();
    builder.add_raw(Tag::new(b"name"), names);
    builder.add_table(&Os2 { us_weight_class: weight, us_width_class: 5, panose_10: panose, ..Default::default() }).expect("OS/2");
    builder.add_table(&Maxp::new(1)).expect("maxp");
    builder.add_table(&Head { units_per_em: 1000, ..Default::default() }).expect("head");
    builder.add_raw(Tag::new(b"glyf"), vec![0u8; 4]);
    builder.build()
}

/// The one listed family of `catalog` as an interface in `language` shows it.
fn shown_in(catalog: &Arc<Catalog>, language: &str) -> String {
    let rows = family_rows(catalog, &FamilyInfos::of(catalog), "", None, &FontFilters::default(), &[], language);
    assert_eq!(rows.len(), 1, "one family");
    rows[0].shown.clone()
}

/// A Chinese interface shows the family's name in its own characters, whatever region the font tags them with, and the
/// name in the other characters only when the font has no nearer one. A Serbian one tells Latin from Cyrillic.
#[trial]
fn a_family_shows_its_name_in_the_script_of_the_interface() {
    let face = |translations: &[(u16, &str)]| catalog_of(&[&translated_face("Test Song", "Regular", "TestSong", 400, [0; 10], translations)]);
    // Taiwan, mainland China (tagged zh-Hans), Hong Kong (tagged zh-Hant), Singapore and Macau.
    const TW: u16 = 0x0404;
    const CN: u16 = 0x0804;
    const HK: u16 = 0x0C04;
    const SG: u16 = 0x1004;
    const MO: u16 = 0x1404;

    let singapore_first = face(&[(SG, "测试宋体"), (MO, "測試宋體")]);
    for language in ["zh-Hant", "zh-hant", "zh-TW", "zh_HK"] {
        assert_eq!(shown_in(&singapore_first, language), "測試宋體", "{language}");
    }
    for language in ["zh", "zh-Hans", "zh-CN"] {
        assert_eq!(shown_in(&singapore_first, language), "测试宋体", "{language}");
    }
    let taiwan_first = face(&[(TW, "測試宋體"), (CN, "测试宋体"), (MO, "測試宋體 MO")]);
    assert_eq!(shown_in(&taiwan_first, "zh-CN"), "测试宋体");
    assert_eq!(shown_in(&taiwan_first, "zh-HK"), "測試宋體 MO", "Macau has the forms of Hong Kong");
    assert_eq!(shown_in(&taiwan_first, "zh-Hant"), "測試宋體");
    let hong_kong = face(&[(TW, "測試宋體"), (HK, "測試宋體 HK"), (MO, "測試宋體 MO")]);
    assert_eq!(shown_in(&hong_kong, "zh-HK"), "測試宋體 HK");
    let english_in_hong_kong = face(&[(TW, "測試宋體"), (CN, "测试宋体"), (HK, "Test Song")]);
    assert_eq!(shown_in(&english_in_hong_kong, "zh-Hant"), "測試宋體", "a name of its own before the repeated English one");
    assert_eq!(shown_in(&face(&[(CN, "测试宋体")]), "zh-Hant"), "测试宋体", "the only Chinese name");
    assert_eq!(shown_in(&face(&[(TW, "Test Song"), (CN, "测试宋体")]), "zh-Hant"), "Test Song", "its name in Traditional Chinese is the English one");

    let latin_in_taiwan = face(&[(CN, "测试宋体"), (ZH_LATN_TW, "Test Song")]);
    assert_eq!(shown_in(&latin_in_taiwan, "zh-Latn-TW"), "Test Song", "Chinese in Latin letters before Chinese characters");
    assert_eq!(shown_in(&latin_in_taiwan, "zh-CN"), "测试宋体");
    let english_in_china = face(&[(CN, "Test Song"), (ZH_LATN_TW, "Ceshi Songti")]);
    assert_eq!(shown_in(&english_in_china, "zh-Bopo"), "Test Song", "Chinese in Bopomofo is nearer to Chinese characters than to Latin letters");

    let serbian = face(&[(0x241A, "Test Pesma"), (0x281A, "Тест Песма")]);
    assert_eq!(shown_in(&serbian, "sr"), "Тест Песма");
    assert_eq!(shown_in(&serbian, "sr-Latn"), "Test Pesma");

    // Inuktitut in syllabics, a script `craft_i18n::Script` does not list, and in Latin letters.
    const IU_CANS: u16 = 0x045D;
    const IU_LATN: u16 = 0x085D;
    let inuktitut = face(&[(IU_CANS, "ᑎᔅᑦ ᓱᖕ"), (IU_LATN, "Test Inngiut")]);
    for language in ["iu-Latn", "iu_CA.UTF-8@latin"] {
        assert_eq!(shown_in(&inuktitut, language), "Test Inngiut", "{language}");
    }
    for language in ["iu", "iu-CA", "iu-Cans", "iu-Cans-CA"] {
        assert_eq!(shown_in(&inuktitut, language), "ᑎᔅᑦ ᓱᖕ", "{language}");
    }
    let english_in_latin = face(&[(IU_CANS, "ᑎᔅᑦ ᓱᖕ"), (IU_LATN, "TEST SONG")]);
    assert_eq!(shown_in(&english_in_latin, "iu-Latn-CA"), "Test Song", "the repeated English name before syllabics");
    let english_in_syllabics = face(&[(IU_CANS, "Test Song"), (IU_LATN, "Test Inngiut")]);
    assert_eq!(shown_in(&english_in_syllabics, "iu-Latn.UTF-8"), "Test Inngiut", "a locale with a character set");
    assert_eq!(shown_in(&face(&[(IU_CANS, "ᑎᔅᑦ ᓱᖕ")]), "iu-Latn-CA"), "ᑎᔅᑦ ᓱᖕ", "the only Inuktitut name");

    // Meitei Mayek is not listed either, and a tag in it is not one in Bengali letters, the usual script of `mni`.
    let manipuri = face(&[(MNI_BENG, "টেস্ট ইশৈ"), (MNI_MTEI, "ꯇꯦꯁ꯭ꯠ ꯏꯁꯩ")]);
    assert_eq!(shown_in(&manipuri, "mni-Mtei"), "ꯇꯦꯁ꯭ꯠ ꯏꯁꯩ");
    assert_eq!(shown_in(&manipuri, "mni"), "টেস্ট ইশৈ");

    // Nor is Phags-pa, and Chinese in it is not Chinese in Han characters.
    let phags_pa = face(&[(CN, "测试宋体"), (ZH_PHAG_CN, "ꡄꡠ ꡛꡟꡃ")]);
    assert_eq!(shown_in(&phags_pa, "zh-Phag"), "ꡄꡠ ꡛꡟꡃ");
    let english_in_han = face(&[(CN, "Test Song"), (ZH_PHAG_CN, "ꡄꡠ ꡛꡟꡃ")]);
    assert_eq!(shown_in(&english_in_han, "zh-CN"), "Test Song", "the repeated English name before Phags-pa");
}

/// An interface in `no` or `nb` shows a Norwegian name under either tag. Nynorsk (`nn`) is another language, so its
/// interface shows the English name.
#[trial]
fn norwegian_and_bokmal_interfaces_show_the_same_family_name() {
    for id in [0x0414, NO] {
        let face = translated_face("Test Family", "Regular", "TestFamily", 400, [0; 10], &[(id, "Testfamilie")]);
        let catalog = catalog_of(&[&face]);
        for language in ["no", "NO", "no-NO", "nb", "nb_NO"] {
            assert_eq!(shown_in(&catalog, language), "Testfamilie", "{id:#06x}, {language}");
        }
        assert_eq!(shown_in(&catalog, "nn"), "Test Family", "{id:#06x}, nn");
    }
}

/// The tag of a Windows language ID can have another language subtag than the interface: `ku-Arab-IQ` for `ckb`, `quz-PE`
/// for `qu` and `fil-PH` for `tl`.
#[trial]
fn an_interface_shows_the_family_name_under_the_windows_id_of_its_language() {
    for (language, id) in [("ckb", 0x0492), ("qu", 0x0C6B), ("tl", 0x0464)] {
        let face = translated_face("Test Family", "Regular", "TestFamily", 400, [0; 10], &[(id, "Own Name")]);
        assert_eq!(shown_in(&catalog_of(&[&face]), language), "Own Name", "{language}");
    }
}

/// Of two names in one language and script, an interface shows the one under its own tag, then the one of its region,
/// then the first. A region can have three digits. A character set or an extension names no region.
#[trial]
fn an_interface_prefers_the_family_name_of_its_own_tag_and_then_of_its_region() {
    const FR_FR: u16 = 0x040C;
    const FR_CA: u16 = 0x0C0C;
    for (language, ids, shown) in [
        // The tags of the two names are `es-ES_tradnl` and `es-ES`, and `ca-ES` and `ca-ES-valencia`.
        ("es-ES", [0x040A, 0x0C0A], "Second"),
        ("ca-ES-valencia", [0x0403, 0x0803], "Second"),
        ("fr_CA.UTF-8", [FR_FR, FR_CA], "Second"),
        // `fr-029`, French in the Caribbean.
        ("fr-Latn-029", [FR_FR, 0x1C0C], "Second"),
        // `ca` is the key of the calendar here.
        ("fr-u-ca-gregory", [FR_FR, FR_CA], "First"),
        // `craft_i18n::scripts` does not read Meitei Mayek.
        ("mni-Mtei-BD-u-nu-mtei", [MNI_MTEI, MNI_MTEI_BD], "Second"),
        // Without a region: the main one of the language and script, which is Spain or Serbia here and not Mexico or
        // Bosnia. A name for `es` is stored under `es-ES`, which comes before `es-ES_tradnl`.
        ("es", [0x080A, 0x0C0A], "Second"),
        ("es", [0x040A, 0x0C0A], "Second"),
        ("es", [0x040A, 0x080A], "First"),
        ("es.UTF-8", [0x080A, 0x0C0A], "Second"),
        // The tags are `nb-NO` and `no`.
        ("no.UTF-8", [0x0414, NO], "Second"),
        ("sr", [0x1C1A, 0x281A], "Second"),
        ("sr_Latn", [0x181A, 0x241A], "Second"),
        ("sr.UTF-8@latin", [0x181A, 0x241A], "Second"),
        ("sr_RS@latin", [0x281A, 0x241A], "Second"),
        // Mongolian is written in Mongolian script in China.
        ("mn-CN", [0x0450, 0x0850], "Second"),
        ("mn-MN", [0x0850, 0x0450], "Second"),
    ] {
        let face = translated_face("Test Family", "Regular", "TestFamily", 400, [0; 10], &[(ids[0], "First"), (ids[1], "Second")]);
        assert_eq!(shown_in(&catalog_of(&[&face]), language), shown, "{language}");
    }
}

/// The name table writer stores a name for a language without a region under the Windows ID of the main region. An
/// interface in that language shows that name, also when the ID of another region comes first, and one of the other
/// region shows the other name.
#[trial]
fn an_interface_shows_the_family_name_written_for_its_language_without_a_region() {
    use craft_font_info::authored_names::{DefaultName, LocalizedName, NameField, write_name_table};

    let defaults = [(1, "Test Family"), (2, "Regular"), (4, "Test Family Regular"), (6, "TestFamily")]
        .map(|(name_id, text)| DefaultName { name_id, text: text.to_owned() });
    let spanish = [("es", "Familia"), ("es-MX", "Familia de México")];
    // Kurdish without a region is in Latin script. Its one Windows ID stands for Arabic script, so the writer keeps the
    // tag.
    let kurdish = [("ku", "Malbat")];
    // Both names are in Mongolian script, which the region says for the first, whose tag the writer keeps.
    let mongolian = [("mn-CN-x-foundry", "China"), ("mn-Mong-MN", "Mongolia")];
    for (names, tags, shown) in [
        (&spanish[..], &["es-MX", "es-ES"][..], &spanish[..]),
        (&kurdish, &["ku"], &kurdish),
        (&mongolian, &["mn-Mong-MN", "mn-CN-x-foundry"], &[("mn-CN", "China")]),
    ] {
        let localized = |&(tag, text): &(&str, &str)| LocalizedName { language: tag.to_owned(), field: NameField::Family, text: text.to_owned() };
        let table = write_name_table(&defaults, &names.iter().map(localized).collect::<Vec<_>>()).expect("a name table");
        let catalog = catalog_of(&[&face_of(table, 400, [0; 10])]);
        let faces = catalog.faces();
        let read = faces[0].localized_families.iter().filter_map(|name| name.language.as_deref()).filter(|tag| !tag.starts_with("en"));
        assert_eq!(read.collect::<Vec<_>>(), tags, "the tags that the catalog reads");
        for (language, text) in shown {
            assert_eq!(shown_in(&catalog, language), *text, "{language}");
        }
    }
}

/// Of two names in Simplified Chinese, an interface shows the one of its own region, whether or not its language tag
/// names the script.
#[trial]
fn a_simplified_chinese_interface_prefers_its_regions_family_name() {
    let face = translated_face("Test Song", "Regular", "TestSong", 400, [0; 10], &[(0x0804, "测试宋体"), (0x1004, "新加坡宋体")]);
    let catalog = catalog_of(&[&face]);
    for language in ["zh-Hans-SG", "zh-SG", "zh_Hans_SG"] {
        assert_eq!(shown_in(&catalog, language), "新加坡宋体", "{language}");
    }
    for language in ["zh-Hans-CN", "zh-CN", "zh-Hans"] {
        assert_eq!(shown_in(&catalog, language), "测试宋体", "{language}");
    }

    // The names of two faces, in either order.
    for [regular, bold] in [[(0x1004, "新加坡宋体"), (0x0804, "测试宋体")], [(0x0804, "测试宋体"), (0x1004, "新加坡宋体")]] {
        let regular = translated_face("Test Song", "Regular", "TestSong", 400, [0; 10], &[regular]);
        let bold = translated_face("Test Song", "Bold", "TestSong-Bold", 700, [0; 10], &[bold]);
        let catalog = catalog_of(&[&regular, &bold]);
        for (language, shown) in [("zh", "测试宋体"), ("zh-CN", "测试宋体"), ("zh-SG", "新加坡宋体")] {
            assert_eq!(shown_in(&catalog, language), shown, "{language}");
        }
    }
}

/// A face that repeats the English family name for the interface language leaves the family the name another of its
/// faces gives, and that repeated name does not make the face a Japanese one.
#[trial]
fn a_repeated_english_family_name_is_no_name_in_the_language() {
    const JA: u16 = 0x0411;
    let face =
        |style: &str, weight: u16, name: &str| translated_face("Test Gothic", style, &format!("TestGothic-{style}"), weight, [0; 10], &[(JA, name)]);
    let repeated = face("Regular", 400, "Test Gothic");
    let japanese = |catalog: &Arc<Catalog>| {
        let mut filters = FontFilters::default();
        filters.script = Some(FontScript::Japanese);
        listed(catalog, &filters, &[])
    };
    let alone = catalog_of(&[&repeated]);
    assert_eq!(shown_in(&alone, "ja"), "Test Gothic");
    assert!(japanese(&alone).is_empty(), "{:?}", japanese(&alone));

    let named = face("Regular", 400, "テストゴシック");
    assert_eq!(japanese(&catalog_of(&[&named])).len(), 1, "a Japanese name lists the family");
    let bold = face("Bold", 700, "テストゴシック");
    assert_eq!(shown_in(&catalog_of(&[&repeated, &bold]), "ja"), "テストゴシック");
    let shouting = translated_face("TEST GOTHIC", "Black", "TestGothic-Black", 900, [0; 10], &[(JA, "TEST GOTHIC")]);
    assert_eq!(shown_in(&catalog_of(&[&repeated, &shouting]), "ja"), "Test Gothic", "the catalog's spelling of the family");

    // The tags of the two names are `mn-Mong-CN` and `mn-Mong-MN`, both in the script that `mn-CN` is written in.
    let mongolian = translated_face("Test Gothic", "Regular", "TestGothic", 400, [0; 10], &[(0x0850, "Test Gothic"), (0x0C50, "Own Name")]);
    assert_eq!(shown_in(&catalog_of(&[&mongolian]), "mn-CN"), "Own Name");
}

/// A system face that the platform's complete list of available fonts leaves out is not in the picker's family list,
/// its style rows or the installed list, and still resolves for a document that names it.
#[trial]
fn the_lists_leave_out_system_fonts_the_platform_does_not_list() {
    let root = std::env::temp_dir().join(format!("craft-font-manager-hidden-{}", std::process::id()));
    let fonts = root.join("System/Library/Fonts");
    std::fs::create_dir_all(&fonts).expect("a temporary font folder");
    let faces = [("Regular", 400), ("Bold", 700), ("Black", 900)].map(|(style, weight)| {
        let file = fonts.join(format!("TestGrotesk-{style}.ttf"));
        std::fs::write(&file, styled_face("Test Grotesk", style, weight)).expect("a font file");
        file
    });
    std::fs::write(fonts.join("Hack.ttf"), epaint_default_fonts::HACK_REGULAR).expect("a font file");
    // The platform lists Regular and Bold; Black and Hack are hidden.
    let named = faces[..2].to_vec();
    let env = FontEnv { os: Os::MacOs, root: root.clone(), home: Some(root.join("home")), ..FontEnv::default() };
    let catalog = Arc::new(Catalog::new(env).with_font_service(false).with_complete_lister(Arc::new(move || named.clone())));
    catalog.rescan();
    let rows = family_rows(&catalog, &FamilyInfos::of(&catalog), "", None, &FontFilters::default(), &[], "en");
    let installed = craft_font_manager::installed::group(&catalog.faces());
    assert_eq!(rows.iter().map(|row| (row.family.as_str(), row.styles)).collect::<Vec<_>>(), [("Test Grotesk", 2)]);
    assert_eq!(installed.iter().map(|f| (f.name.as_str(), f.faces.len())).collect::<Vec<_>>(), [("Test Grotesk", 2)]);
    assert!(catalog.resolve("Hack", "Regular").is_some_and(|(face, _)| face.is_hidden()), "a hidden family still resolves");
    assert!(catalog.resolve("Test Grotesk", "Black").is_some_and(|(face, _)| face.style == "Black"), "a hidden style still resolves");

    let (mut fx, _) = rig(catalog, vec![]);
    open(&mut fx);
    let family = fx.by_label("Test Grotesk").expect("the family row");
    fx.access(AccessActionKind::Expand, &family);
    fx.settle();
    let (bold, black) = (present(&fx, "Bold"), present(&fx, "Black"));
    drop(fx);
    let _ = std::fs::remove_dir_all(&root);
    assert!(bold && !black, "the open family lists only its listed styles");
}

/// A family whose faces spell its name in different cases is one family: when the platform hides the face that gives
/// the family its spelling, the row still counts the listed faces spelled otherwise, and Show Similar Fonts still
/// finds the family under the other spelling.
#[trial]
fn a_hidden_face_does_not_hide_the_listed_faces_spelled_in_another_case() {
    let root = std::env::temp_dir().join(format!("craft-font-manager-hidden-case-{}", std::process::id()));
    let fonts = root.join("System/Library/Fonts");
    std::fs::create_dir_all(&fonts).expect("a temporary font folder");
    let sans = [2, 11, 6, 4, 2, 2, 2, 2, 2, 4];
    let serif = [2, 2, 6, 3, 5, 4, 5, 2, 3, 4];
    let specs = [
        ("A-Regular", "Test Sans", "Regular", 400, sans),
        ("B-Bold", "TEST SANS", "Bold", 700, sans),
        ("C-Black", "TEST SANS", "Black", 900, sans),
        ("D-Serif", "Aaa Serif", "Regular", 400, serif),
    ];
    let faces = specs.map(|(name, family, style, weight, panose)| {
        let file = fonts.join(format!("{name}.ttf"));
        std::fs::write(&file, classified_face(family, style, weight, panose)).expect("a font file");
        file
    });
    // The platform lists all but Regular, which sorts first and spells the family.
    let named = faces[1..].to_vec();
    let env = FontEnv { os: Os::MacOs, root: root.clone(), home: Some(root.join("home")), ..FontEnv::default() };
    let catalog = Arc::new(Catalog::new(env).with_font_service(false).with_complete_lister(Arc::new(move || named.clone())));
    catalog.rescan();
    let infos = FamilyInfos::of(&catalog);
    let rows = family_rows(&catalog, &infos, "", None, &FontFilters::default(), &[], "en");
    let mut similar = FontFilters::default();
    similar.similar = Some("TEST SANS".into());
    let ranked = family_rows(&catalog, &infos, "", None, &similar, &[], "en");
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(rows.iter().map(|row| (row.family.as_str(), row.styles)).collect::<Vec<_>>(), [("Aaa Serif", 1), ("Test Sans", 2)]);
    assert_eq!(ranked.iter().map(|row| row.family.as_str()).collect::<Vec<_>>(), ["Test Sans", "Aaa Serif"], "the nearest family first");
}

/// Thai coverage comes from the face's `cmap` and Japanese from its `OS/2` code pages and Unicode ranges, which the
/// scan's records do not hold: a Thai face and a CJK face each pass their own script's filter and not the other's.
#[trial]
fn a_thai_and_a_cjk_face_each_pass_their_own_scripts_filter() {
    const THAI: &[u8] = include_bytes!("../../../font-subset/tests/data/sarabun/Sarabun-Regular.ttf");
    const CJK: &[u8] = include_bytes!("../../../ui-contract/tests/fonts/NotoSansCJKsc-test.otf");
    let catalog = catalog_of(&[INTER_REGULAR, THAI, CJK]);
    let with = |script: FontScript| {
        let mut filters = FontFilters::default();
        filters.script = Some(script);
        listed(&catalog, &filters, &[])
    };
    let (thai, japanese) = (with(FontScript::Thai), with(FontScript::Japanese));
    assert!(thai.iter().any(|family| family.contains("Sarabun")) && !thai.iter().any(|family| family.contains("CJK")), "Thai: {thai:?}");
    assert!(
        japanese.iter().any(|family| family.contains("CJK")) && !japanese.iter().any(|family| family.contains("Sarabun")),
        "Japanese: {japanese:?}"
    );
    assert!(!thai.iter().chain(&japanese).any(|family| family.contains("Inter")), "Inter covers neither");
}

/// A face named `family` whose `cmap` maps the basic Latin letters and `extra`: only the tables the catalog and the
/// coverage read, with an empty `glyf` so it counts as drawable.
fn face_mapping(family: &str, extra: &[char]) -> Vec<u8> {
    use write_fonts::FontBuilder;
    use write_fonts::tables::cmap::Cmap;
    use write_fonts::tables::maxp::Maxp;
    use write_fonts::tables::name::{Name, NameRecord};
    use write_fonts::tables::os2::Os2;
    use write_fonts::types::{GlyphId, NameId, Tag};

    let chars: Vec<char> = ('A'..='Z').chain('a'..='z').chain(extra.iter().copied()).collect();
    let cmap = Cmap::from_mappings(chars.iter().zip(1u32..).map(|(&c, g)| (c, GlyphId::new(g)))).expect("a cmap");
    let mut records = vec![
        NameRecord::new(3, 1, 0x409, NameId::new(1), family.to_owned().into()),
        NameRecord::new(3, 1, 0x409, NameId::new(2), "Regular".to_owned().into()),
        NameRecord::new(3, 1, 0x409, NameId::new(4), format!("{family} Regular").into()),
        NameRecord::new(3, 1, 0x409, NameId::new(6), format!("{}-Regular", family.replace(' ', "")).into()),
    ];
    records.sort_by_key(|r| r.name_id);
    let mut builder = FontBuilder::new();
    builder.add_table(&Name::new(records)).expect("name");
    builder.add_table(&Os2 { us_weight_class: 400, us_width_class: 5, ..Default::default() }).expect("OS/2");
    builder.add_table(&cmap).expect("cmap");
    builder.add_table(&Maxp::new(u16::try_from(chars.len() + 1).expect("few glyphs"))).expect("maxp");
    builder.add_raw(Tag::new(b"glyf"), vec![0u8; 4]);
    builder.build()
}

/// An Indic script is read from the face's `cmap` (KA and vowel sign AA); no code page marks it. A face with
/// Devanagari passes the Devanagari filter, not the Gujarati one, and Latin-only and Thai faces pass neither.
#[trial]
fn an_indic_face_passes_its_own_scripts_filter() {
    const THAI: &[u8] = include_bytes!("../../../font-subset/tests/data/sarabun/Sarabun-Regular.ttf");
    let deva = face_mapping("Test Devanagari", &['\u{0915}', '\u{093E}']);
    // A lone KA, as a symbol font might carry, is not coverage.
    let ka_only = face_mapping("Test Lone Ka", &['\u{0A95}']);
    let catalog = catalog_of(&[INTER_REGULAR, THAI, &deva, &ka_only]);
    let with = |script: FontScript| {
        let mut filters = FontFilters::default();
        filters.script = Some(script);
        listed(&catalog, &filters, &[])
    };
    let devanagari = with(FontScript::Devanagari);
    assert!(devanagari.iter().any(|family| family.contains("Test Devanagari")), "Devanagari: {devanagari:?}");
    assert!(!devanagari.iter().any(|family| family.contains("Inter") || family.contains("Sarabun")), "Devanagari: {devanagari:?}");
    assert!(with(FontScript::Gujarati).is_empty(), "nothing covers Gujarati: {:?}", with(FontScript::Gujarati));
}

/// Indic presets combine the Noto family name with actual script coverage; South Indian includes any of its four scripts.
#[trial]
fn indic_presets_match_noto_family_and_script_group() {
    let faces = [
        face_mapping("Noto Sans Devanagari", &['\u{0915}', '\u{093E}']),
        face_mapping("Noto Serif Devanagari", &['\u{0915}', '\u{093E}']),
        face_mapping("Noto Sans Gujarati", &['\u{0A95}', '\u{0ABE}']),
        face_mapping("Noto Serif Gujarati", &['\u{0A95}', '\u{0ABE}']),
        face_mapping("Noto Sans Tamil", &['\u{0B95}', '\u{0BBE}']),
        face_mapping("Noto Sans Telugu", &['\u{0C15}', '\u{0C3E}']),
        face_mapping("Noto Sans Kannada", &['\u{0C95}', '\u{0CBE}']),
        face_mapping("Noto Sans Malayalam", &['\u{0D15}', '\u{0D3E}']),
        face_mapping("Noto Serif Tamil", &['\u{0B95}', '\u{0BBE}']),
        face_mapping("Other Devanagari", &['\u{0915}', '\u{093E}']),
        face_mapping("Noto Serif Latin", &[]),
    ];
    let face_refs: Vec<&[u8]> = faces.iter().map(Vec::as_slice).collect();
    let catalog = catalog_of(&face_refs);
    let with = |preset| {
        let mut filters = FontFilters::default();
        filters.indic_preset = Some(preset);
        assert!(filters.any(), "an Indic preset narrows the list");
        listed(&catalog, &filters, &[])
    };

    for (preset, expected) in [
        (IndicFontPreset::NotoSansDevanagari, vec!["Noto Sans Devanagari"]),
        (IndicFontPreset::NotoSerifDevanagari, vec!["Noto Serif Devanagari"]),
        (IndicFontPreset::NotoSansGujarati, vec!["Noto Sans Gujarati"]),
        (IndicFontPreset::NotoSerifGujarati, vec!["Noto Serif Gujarati"]),
        (IndicFontPreset::NotoSansSouthIndian, vec!["Noto Sans Tamil", "Noto Sans Telugu", "Noto Sans Kannada", "Noto Sans Malayalam"]),
        (IndicFontPreset::NotoSerifSouthIndian, vec!["Noto Serif Tamil"]),
    ] {
        let found = with(preset);
        let found: Vec<&str> = found.iter().map(String::as_str).collect();
        assert_eq!(found.len(), expected.len(), "{preset:?}: {found:?}");
        for family in expected {
            assert!(found.contains(&family), "{preset:?} should include {family}: {found:?}");
        }
    }
}

/// A served family has no local face, so its scripts are unknown: a script filter keeps it listed.
#[trial]
fn a_script_filter_keeps_a_served_family() {
    let mut filters = FontFilters::default();
    filters.script = Some(FontScript::Thai);
    let (mut fx, _) = rig_with(catalog_of(&[INTER_REGULAR]), vec!["Gotham".to_owned()], FontPickerSettings::default(), Some(filters));
    open(&mut fx);
    assert!(present(&fx, "Gotham"), "the served family lists");
    assert!(!present(&fx, "Inter"), "a local family without Thai is filtered out");
}

#[trial]
fn an_indic_preset_excludes_a_served_family_with_unknown_script_coverage() {
    let mut filters = FontFilters::default();
    filters.indic_preset = Some(IndicFontPreset::NotoSansDevanagari);
    let (mut fx, _) = rig_with(catalog_of(&[INTER_REGULAR]), vec!["Noto Sans Tamil".to_owned()], FontPickerSettings::default(), Some(filters));
    open(&mut fx);
    assert!(!present(&fx, "Noto Sans Tamil"), "unknown coverage must not pass a Devanagari preset");
}

/// The families of `rows` that `pick` keeps.
fn families_where(rows: &[FamilyRow], pick: impl Fn(&FamilyRow) -> bool) -> Vec<String> {
    rows.iter().filter(|row| pick(row)).map(|row| row.family.clone()).collect()
}

/// With `language_fonts_first`, the browse list puts the families that cover the interface language's script in a
/// group right under the recents and still lists every family below it, in the order it had without the group. A
/// Latin interface, a typed query, a filter and the setting off list as without it.
#[trial]
fn the_interface_languages_fonts_list_as_a_group_under_the_recents() {
    const THAI: &[u8] = include_bytes!("../../../font-subset/tests/data/sarabun/Sarabun-Regular.ttf");
    let catalog = catalog_of(&[INTER_REGULAR, THAI, epaint_default_fonts::HACK_REGULAR]);
    let infos = FamilyInfos::of(&catalog);
    let none = FontFilters::default();
    let all = family_rows(&catalog, &infos, "", None, &none, &[], "th");
    let hack = all.iter().find(|row| row.family.contains("Hack")).expect("the Hack row").family.clone();
    let mut settings = FontPickerSettings::default();
    settings.recent = vec![hack.clone()];
    let off = family_rows(&catalog, &infos, "", Some(&settings), &none, &[], "th");
    assert!(off.iter().all(|row| !row.language_group), "the setting is off by default: {off:?}");

    settings.language_fonts_first = true;
    let rows = family_rows(&catalog, &infos, "", Some(&settings), &none, &[], "th");
    assert!(rows[0].recent && rows[0].family == hack, "the recents stay first: {rows:?}");
    let group = families_where(&rows, |row| row.language_group);
    assert!(group.len() == 1 && group[0].contains("Sarabun"), "only the Thai family is in the group: {group:?}");
    assert!(rows[1].language_group, "the group follows the recents: {rows:?}");
    let below = |rows: &[FamilyRow]| families_where(rows, |row| !row.recent && !row.language_group);
    assert_eq!(below(&rows), below(&off), "every family lists below the group as before");
    assert!(below(&rows).iter().any(|family| family.contains("Sarabun")), "the Thai family lists again below the group");

    let latin = family_rows(&catalog, &infos, "", Some(&settings), &none, &[], "en");
    assert!(latin.iter().all(|row| !row.language_group), "an English interface has no group: {latin:?}");
    let typed = family_rows(&catalog, &infos, "Sa", Some(&settings), &none, &[], "th");
    assert!(typed.iter().all(|row| !row.language_group), "a typed query lists matches only: {typed:?}");
    let mut latin_only = FontFilters::default();
    latin_only.script = Some(FontScript::Latin);
    let filtered = family_rows(&catalog, &infos, "", Some(&settings), &latin_only, &[], "th");
    assert!(filtered.iter().all(|row| !row.language_group), "a filter lists the filtered families only: {filtered:?}");
}

/// A language's script comes from its script subtag when it has one: Punjabi in Arabic script is not Gurmukhi, and
/// Serbian in Latin script has no group.
#[trial]
fn a_languages_script_subtag_names_its_script() {
    assert_eq!(FontScript::of_language("pa"), Some(FontScript::Gurmukhi));
    assert_eq!(FontScript::of_language("pa-Arab"), None);
    assert_eq!(FontScript::of_language("zh-Hant-TW"), Some(FontScript::EastAsian));
    assert_eq!(FontScript::of_language("ja_JP"), Some(FontScript::Japanese));
    assert_eq!(FontScript::of_language("sr-Latn"), None);
    assert_eq!(FontScript::of_language("pt-BR"), None);
    assert_eq!(FontScript::of_language("ja-Hrkt"), Some(FontScript::Japanese));
    assert_eq!(FontScript::of_language("zh-Hanb"), Some(FontScript::EastAsian));
    assert_eq!(FontScript::of_language("en-u-nu-deva"), None, "an extension's subtag is no script");
    assert_eq!(FontScript::of_language("ja-u-nu-thai"), Some(FontScript::Japanese), "an extension's subtag is no script");
    assert_eq!(FontScript::of_language("en-x-deva"), None, "a private-use subtag is no script");
}

/// In a Japanese interface with `language_fonts_first`, the open list shows the CJK family above Inter, which sorts
/// before it by name.
#[trial]
fn the_open_list_shows_the_interface_languages_fonts_above_the_others() {
    const CJK: &[u8] = include_bytes!("../../../ui-contract/tests/fonts/NotoSansCJKsc-test.otf");
    let catalog = catalog_of(&[INTER_REGULAR, CJK]);
    let all = family_rows(&catalog, &FamilyInfos::of(&catalog), "", None, &FontFilters::default(), &[], "ja");
    let shown = |part: &str| all.iter().find(|row| row.family.contains(part)).expect("a family row").shown.clone();
    let (cjk, inter) = (shown("CJK"), shown("Inter"));
    assert!(all.iter().position(|row| row.shown == inter) < all.iter().position(|row| row.shown == cjk), "Inter sorts first by name");

    let (i18n, problems) = craft_i18n::I18n::new(craft_font_manager::CATALOGS, &["ja"]);
    assert!(problems.is_empty(), "{problems:?}");
    let lang = i18n.from_code("ja").expect("Japanese");
    let jobs = Arc::new(craft_host::ManualJobs::new());
    let host = craft_host::Host::builder(craft_host::AppInfo { id: "trial", name: "Trial", version: "0" })
        .i18n(Arc::new(i18n))
        .lang(lang)
        .jobs(jobs.clone())
        .build();
    let mut settings = FontPickerSettings::default();
    settings.language_fonts_first = true;
    let mut family = String::new();
    let mut fx = Fixture::new(move |ui| {
        FontPicker::new("Font family", Bind::bound(&mut family), &catalog).settings(Bind::bound(&mut settings)).show(ui);
    });
    fx.host(Arc::new(host));
    fx.in_room(Room::Window);
    fx.settle();
    open(&mut fx);
    for _ in 0..3 {
        jobs.run_all();
        fx.settle();
    }
    let (cjk_row, inter_row) = (fx.by_label(&cjk).expect("the CJK family row"), fx.by_label(&inter).expect("the Inter row"));
    assert!(cjk_row.rect.top() < inter_row.rect.top(), "the CJK family lists above Inter: {:?} {:?}", cjk_row.rect, inter_row.rect);
}

/// The `Plain` list names the language's group with a heading of its own, between the recents and all fonts, and it
/// does not wait for the group: while the script reads are still to run it lists without loading.
#[trial]
fn a_plain_box_lists_at_once_and_heads_the_interface_languages_fonts() {
    const CJK: &[u8] = include_bytes!("../../../ui-contract/tests/fonts/NotoSansCJKsc-test.otf");
    let catalog = catalog_of(&[INTER_REGULAR, CJK]);
    let (i18n, problems) = craft_i18n::I18n::new(craft_font_manager::CATALOGS, &["ja"]);
    assert!(problems.is_empty(), "{problems:?}");
    let lang = i18n.from_code("ja").expect("Japanese");
    let jobs = Arc::new(craft_host::ManualJobs::new());
    let host = craft_host::Host::builder(craft_host::AppInfo { id: "trial", name: "Trial", version: "0" })
        .i18n(Arc::new(i18n))
        .lang(lang)
        .jobs(jobs.clone())
        .build();
    let mut settings = FontPickerSettings::default();
    settings.language_fonts_first = true;
    settings.recent = vec!["Inter".to_owned()];
    let mut family = String::new();
    let mut fx = Fixture::new(move |ui| {
        FontPicker::new("Font family", Bind::bound(&mut family), &catalog)
            .settings(Bind::bound(&mut settings))
            .kind(FontPickerKind::Plain)
            .name_click(NameClick::OpensList)
            .show(ui);
    });
    fx.host(Arc::new(host));
    fx.in_room(Room::Window);
    fx.settle();
    let field = fx.by_label("Font family").expect("the family field");
    fx.click(&field);
    fx.settle();

    let words = FontPickerWords::default();
    let heading = words.language_fonts.fill(&[("script", words.script_japanese.as_str())]);
    let (recently, all) = (words.recently_used.as_str(), words.all_fonts.as_str());
    assert!(present(&fx, all), "the families list while the script reads wait");
    assert!(!present(&fx, words.information_loading.as_str()), "the list does not wait for the group");
    assert!(!present(&fx, &heading), "no heading stands over a group with no rows");

    for _ in 0..3 {
        jobs.run_all();
        fx.settle();
    }
    let top = |label: &str| fx.by_label(label).expect("a heading").rect.top();
    assert!(top(recently) < top(&heading), "the group's heading follows the recents");
    assert!(top(&heading) < top(all), "the group stands above all fonts");
}

#[trial]
fn a_host_set_keeps_only_its_families_and_an_ordered_one_lists_them_in_its_order() {
    let catalog = three_faces();
    let all = listed(&catalog, &FontFilters::default(), &[]);
    // The host keeps canonical lowercase names.
    let members = vec![all[2].to_ascii_lowercase(), all[0].to_ascii_lowercase()];
    let mut on = FontFilters::default();
    on.sets = vec!["document".to_owned()];

    let plain = [FamilySet::new("document", "Document", &members)];
    assert_eq!(listed(&catalog, &on, &plain), [all[0].clone(), all[2].clone()], "its families, in the name order");

    let ordered = [FamilySet::new("document", "Document", &members).ordered()];
    assert_eq!(listed(&catalog, &on, &ordered), [all[2].clone(), all[0].clone()], "its families, in its own order");

    let disabled = [FamilySet::new("document", "Document", &members).ordered().enabled(false)];
    assert_eq!(listed(&catalog, &on, &disabled), all, "a disabled set's key filters nothing");
    assert_eq!(listed(&catalog, &on, &[]), all, "a key naming no set filters nothing");
}

/// An open library list over three families, in `layout`, keeping `filters`: a Document set with its own toggle, and
/// `more` sets after Starred (Ubuntu), Display (Hack), Body (Inter) and the disabled Gone and Empty in the menu
/// "Library".
fn set_menu_rig(layout: FilterLayout, filters: &Rc<RefCell<FontFilters>>, more: usize) -> Fixture {
    let catalog = three_faces();
    let filters = Rc::clone(filters);
    let (hack, inter, ubuntu) = (vec!["Hack".to_owned()], vec!["Inter".to_owned()], vec!["Ubuntu".to_owned()]);
    let numbered: Vec<(String, String)> = (0..more).map(|at| (format!("more-{at}"), format!("Shelf {at}"))).collect();
    let mut settings = FontPickerSettings::default();
    let mut family = "Inter".to_owned();
    let mut fx = Fixture::new(move |ui| {
        let mut sets = vec![
            FamilySet::new("document", "Document", &hack),
            FamilySet::new("starred", "Starred", &ubuntu).menu("Library"),
            FamilySet::new("display", "Display", &hack).menu("Library").section("Collections").series(1),
            // A name made at run time is the same menu and section.
            FamilySet::new("body", "Body", &inter).menu("Library".to_owned()).section("Collections".to_owned()).series(200),
            FamilySet::new("gone", "Gone", &[]).menu("Library").section("Tags").enabled(false).hint("Nothing in it is installed"),
            FamilySet::new("empty", "Empty", &[]).menu("Library").section("Tags").enabled(false),
        ];
        sets.extend(numbered.iter().map(|(key, name)| FamilySet::new(key, name.clone(), &ubuntu).menu("Library").section("Tags")));
        let mut filters = filters.borrow_mut();
        FontPicker::new("Font family", Bind::bound(&mut family), &catalog)
            .settings(Bind::bound(&mut settings))
            .filters(Bind::bound(&mut filters))
            .filter_layout(layout)
            .sets(&sets)
            .show(ui);
    });
    // Tall enough for every row under the filters, so a missing row is a filtered one.
    fx.room(Room::Window.size() * 1.5);
    fx.settle();
    open(&mut fx);
    fx
}

/// Opens the menu "Library" of a [`set_menu_rig`] and clicks its entry `entry`.
fn pick_from_menu(fx: &mut Fixture, entry: &str) {
    fx.click(&fx.by_label("Library").expect("the menu's dropdown")).settle();
    fx.click(&fx.by_label(entry).unwrap_or_else(|| panic!("the menu lists {entry}"))).settle();
}

/// The families whose rows show.
fn rows_shown(fx: &Fixture) -> Vec<&'static str> {
    ["Hack", "Inter", "Ubuntu"].into_iter().filter(|family| fx.by_label(&format!("Favorite {family}")).is_some()).collect()
}

/// Sets with a menu share one dropdown in both filter layouts: a pick narrows the list to that set and turns the
/// menu's other sets off, and Any turns them all off. Sets outside the menu keep their state.
#[trial]
fn sets_with_a_menu_are_picked_one_at_a_time_from_its_dropdown() {
    for layout in [FilterLayout::Chips, FilterLayout::Toolbar] {
        let filters = Rc::new(RefCell::new(FontFilters::default()));
        let mut fx = set_menu_rig(layout, &filters, 0);
        assert!(fx.by_label("Display").is_none(), "a set with a menu has no toggle of its own ({layout:?})");
        assert_eq!(rows_shown(&fx), ["Hack", "Inter", "Ubuntu"]);

        pick_from_menu(&mut fx, "Display");
        assert_eq!((rows_shown(&fx), filters.borrow().sets.clone()), (vec!["Hack"], vec!["display".to_owned()]));
        pick_from_menu(&mut fx, "Body");
        assert_eq!((rows_shown(&fx), filters.borrow().sets.clone()), (vec!["Inter"], vec!["body".to_owned()]));

        filters.borrow_mut().sets.insert(0, "document".to_owned());
        fx.settle();
        assert!(rows_shown(&fx).is_empty(), "sets that are on narrow together");
        pick_from_menu(&mut fx, "Any");
        assert_eq!((rows_shown(&fx), filters.borrow().sets.clone()), (vec!["Hack"], vec!["document".to_owned()]));
    }
}

/// Of a menu's sets that are on, the first enabled one filters, as the dropdown shows. A pick of the entry it shows
/// turns the others off, and Any does so for a disabled one.
#[trial]
fn a_menu_with_several_sets_on_filters_by_the_one_it_shows_until_a_pick() {
    let filters = Rc::new(RefCell::new(FontFilters::default()));
    let mut fx = set_menu_rig(FilterLayout::Chips, &filters, 0);
    let keys = |keys: &[&str]| keys.iter().map(|key| (*key).to_owned()).collect::<Vec<_>>();
    filters.borrow_mut().sets = keys(&["gone", "body", "display", "document"]);
    fx.settle();
    assert_eq!(rows_shown(&fx), ["Hack"], "Display, the first in the host's order, filters");
    pick_from_menu(&mut fx, "Display");
    assert_eq!(filters.borrow().sets, keys(&["document", "display"]));

    filters.borrow_mut().sets = keys(&["gone", "document"]);
    fx.settle();
    pick_from_menu(&mut fx, "Any");
    assert_eq!(filters.borrow().sets, keys(&["document"]), "Any also turns a disabled set off");
}

/// The wheel over a menu's box previews an entry while the list is open: no set changes, and Escape brings the entry
/// it showed back. A click in the list picks.
#[trial]
fn the_wheel_over_an_open_set_menu_changes_no_set_until_a_pick() {
    let keys = |keys: &[&str]| keys.iter().map(|key| (*key).to_owned()).collect::<Vec<_>>();
    let on = keys(&["gone", "display", "body"]);
    let filters = Rc::new(RefCell::new(FontFilters::default()));
    let mut fx = set_menu_rig(FilterLayout::Chips, &filters, 0);
    filters.borrow_mut().sets = on.clone();
    fx.settle();
    let painted = |fx: &Fixture, text: &str| fx.texts().iter().filter(|painted| painted.text == text).count();
    fx.click(&fx.by_label("Library").expect("the menu's dropdown")).settle();
    assert_eq!((painted(&fx, "Display"), painted(&fx, "Body")), (2, 1), "the box shows Display, and the list both");
    fx.frame(vec![wheel_lines(-1.0)]);
    fx.settle();
    assert_eq!((painted(&fx, "Display"), painted(&fx, "Body")), (1, 2), "the box previews Body");
    assert_eq!(filters.borrow().sets, on, "a preview changes no set");
    fx.key(Key::Escape, Modifiers::NONE);
    fx.settle();
    assert!(painted(&fx, "Body") < 2, "Escape takes Body out of the box");
    assert_eq!(filters.borrow().sets, on, "Escape leaves every set as it was");
    pick_from_menu(&mut fx, "Body");
    assert_eq!(filters.borrow().sets, keys(&["body"]));
}

/// The reason of a disabled set is no description of an enabled one.
#[trial]
fn an_enabled_set_in_a_menu_does_not_show_its_disabled_reason() {
    let catalog = three_faces();
    let hack = vec!["Hack".to_owned()];
    let (mut settings, mut filters, mut family) = (FontPickerSettings::default(), FontFilters::default(), "Inter".to_owned());
    filters.sets = vec!["on".to_owned()];
    let mut fx = Fixture::new(move |ui| {
        let sets = [
            FamilySet::new("on", "On", &hack).menu("Library").hint("No fonts for On"),
            FamilySet::new("off", "Off", &[]).menu("Library").enabled(false).hint("No fonts for Off"),
        ];
        FontPicker::new("Font family", Bind::bound(&mut family), &catalog)
            .settings(Bind::bound(&mut settings))
            .filters(Bind::bound(&mut filters))
            .sets(&sets)
            .show(ui);
    });
    fx.room(Room::Window.size() * 1.5);
    fx.settle();
    open(&mut fx);
    fx.click(&fx.by_label("Library").expect("the menu's dropdown")).settle();
    let described = |fx: &Fixture, text: &str| fx.tree().keys().into_iter().any(|key| fx.tree().description_of(key) == Some(text));
    assert!(described(&fx, "No fonts for Off"), "the disabled set gives its reason");
    assert!(!described(&fx, "No fonts for On"), "the enabled one has none");
}

/// The menu groups its sets under their section headings, and a disabled set stays listed but cannot be picked.
#[trial]
fn a_set_menu_shows_its_sections_and_keeps_disabled_sets_from_being_picked() {
    let filters = Rc::new(RefCell::new(FontFilters::default()));
    let mut fx = set_menu_rig(FilterLayout::Chips, &filters, 0);
    fx.click(&fx.by_label("Library").expect("the menu's dropdown")).settle();
    let top = |text: &str| fx.texts().iter().find(|painted| painted.text == text).map(|painted| painted.rect.top());
    let order: Vec<Option<f32>> = ["Starred", "Collections", "Display", "Body", "Tags", "Gone"].into_iter().map(top).collect();
    assert!(order.iter().all(Option::is_some), "every entry and heading shows: {order:?}");
    assert!(order.is_sorted(), "each section's sets follow its heading: {order:?}");
    for disabled in ["Gone", "Empty"] {
        fx.click(&fx.by_label(disabled).unwrap_or_else(|| panic!("the disabled set {disabled} is listed"))).settle();
        assert!(filters.borrow().sets.is_empty(), "the disabled set {disabled} is not picked");
    }
}

/// A menu of many sets has a search field, which finds a set by its name.
#[trial]
fn a_menu_of_many_sets_is_searched_by_name() {
    let filters = Rc::new(RefCell::new(FontFilters::default()));
    let mut fx = set_menu_rig(FilterLayout::Chips, &filters, 300);
    fx.click(&fx.by_label("Library").expect("the menu's dropdown")).settle();
    fx.type_text("Shelf 287").settle();
    assert!(fx.by_label("Shelf 12").is_none(), "the search leaves the matches");
    fx.click(&fx.by_label("Shelf 287").expect("the search lists the set")).settle();
    assert_eq!((rows_shown(&fx), filters.borrow().sets.clone()), (vec!["Ubuntu"], vec!["more-287".to_owned()]));
}

#[trial]
fn a_picker_that_stops_showing_with_a_preview_is_reported_once_in_ended_previews() {
    let catalog = catalog_of(&[INTER_REGULAR, epaint_default_fonts::HACK_REGULAR]);
    let shown = Rc::new(Cell::new(true));
    let id = Rc::new(Cell::new(None));
    let (visible, at) = (Rc::clone(&shown), Rc::clone(&id));
    let mut family = String::new();
    let mut fx = Fixture::new(move |ui| {
        if visible.get() {
            let out = FontPicker::new("Font family", Bind::bound(&mut family), &catalog).show(ui);
            at.set(Some(out.edit.response.id));
        }
        // Evicted memory drops in the next component's run, so the window keeps showing one.
        craft_ui::display::Text::new("Size").show(ui);
    });
    fx.in_room(Room::Window);
    fx.settle();
    let hover_hack = |fx: &mut Fixture| {
        open(fx);
        let hack = fx.by_label("Hack").expect("the Hack row");
        fx.frame(vec![Event::PointerMoved(hack.center())]);
        fx.settle();
    };

    hover_hack(&mut fx);
    fx.key(Key::Escape, Modifiers::NONE);
    fx.settle();
    assert!(take_output(fx.ctx()).ended_previews.is_empty(), "a picker that ended its own preview names none");

    hover_hack(&mut fx);
    shown.set(false);
    fx.settle();
    // Past the eviction grace, which ends the picker's shown life.
    fx.advance(1.0);
    fx.idle(3);
    let ended = take_output(fx.ctx()).ended_previews;
    assert_eq!(ended.iter().filter(|ended| Some(**ended) == id.get()).count(), 1, "the picker that stopped showing is named once: {ended:?}");
}

#[trial]
fn samples_on_white_paint_dark_ink_on_a_lighter_paper_in_a_dark_theme() {
    let white_papers = |on_white: bool| {
        let mut settings = FontPickerSettings::default();
        settings.samples_on_white = on_white;
        let (mut fx, _) = rig_with(three_faces(), vec![], settings, None);
        fx.theme(Mode::Dark, Contrast::Standard);
        fx.settle();
        open(&mut fx);
        fx.frame_shapes().into_iter().filter(|shape| matches!(shape, Shape::Rect(rect) if rect.fill == Color32::WHITE)).count()
    };
    assert!(white_papers(true) >= 3, "each family's sample sits on a white paper, in a dark theme");
    assert_eq!(white_papers(false), 0, "without the setting no sample paper is white");
}

#[trial]
fn samples_on_white_also_put_a_host_rows_sample_on_a_white_paper() {
    let white_papers = |on_white: bool, host: Vec<Vec<HostFontRow>>| {
        let mut settings = FontPickerSettings::default();
        settings.samples_on_white = on_white;
        let (mut fx, _) = rig_full(three_faces(), vec![], settings, None, host, None);
        fx.theme(Mode::Dark, Contrast::Standard);
        fx.settle();
        open(&mut fx);
        fx.frame_shapes().into_iter().filter(|shape| matches!(shape, Shape::Rect(rect) if rect.fill == Color32::WHITE)).count()
    };
    let host = || vec![vec![HostFontRow::face("document", "Document Sans", Some(FontRef::proportional()))]];
    assert_eq!(white_papers(true, host()), white_papers(true, Vec::new()) + 1, "the host face row's sample sits on a white paper too");
    assert_eq!(white_papers(false, host()), 0, "without the setting no sample paper is white");
}

/// The preview size None takes the format badges out of the rows along with the samples; a size shows both
/// (storytold/photocraft#32324).
#[trial]
fn preview_size_none_hides_the_format_badges_with_the_samples() {
    for (preview, shown) in [(FontPreviewSize::None, false), (FontPreviewSize::Small, true)] {
        let mut settings = FontPickerSettings::default();
        settings.preview = preview;
        let (mut fx, _) = rig_with(catalog_of(&[INTER_REGULAR]), vec![], settings, None);
        open(&mut fx);
        assert!(fx.by_label("Inter").is_some(), "{preview:?}: the family's row");
        assert_eq!(fx.by_label("Inter: Sample").is_some(), shown, "{preview:?}: the sample");
        let badge = fx.texts().iter().any(|painted| matches!(painted.text.as_str(), "O" | "TT" | "VAR"));
        assert_eq!(badge, shown, "{preview:?}: the format badge");
    }
}

/// A Small preview row is at least the caption line high, so the band where a sample shows its "Unavailable" note lies
/// whole inside the row in sizes whose caption line is taller than the row. Where the caption line fits, the row keeps
/// its height.
#[trial]
fn a_small_preview_row_holds_a_caption_line_taller_than_the_row() {
    let shown = |sizes: &[u8]| {
        let mut settings = FontPickerSettings::default();
        settings.preview = FontPreviewSize::Small;
        let (mut fx, _) = rig_with(catalog_of(&[INTER_REGULAR]), vec![], settings, None);
        let mut root = RootEnv::default();
        root.sizes = Arc::new(craft_theme::AppSizes::parse(sizes).expect("the sizes parse"));
        fx.root(root).settle();
        open(&mut fx);
        let row = fx.by_label("Inter").expect("the Inter row").rect;
        let sample = fx.by_label("Inter: Sample").expect("the row's sample").rect;
        (row, sample)
    };
    let (row, sample) = shown(br#"{"all":{"typography.caption.line_height":48}}"#);
    assert!(sample.height() >= 47.5, "the sample's band holds the 48-point caption line: {sample:?} in {row:?}");
    assert!(row.expand(0.5).contains_rect(sample), "the band lies whole inside its row: {sample:?} in {row:?}");
    let (plain, _) = shown(br#"{"all":{}}"#);
    let (short, _) = shown(br#"{"all":{"typography.caption.size":8,"typography.caption.line_height":8}}"#);
    assert_eq!(plain.height(), short.height(), "a caption line the row already holds leaves the row's height alone");
}

/// A picker as the character controls host it: a given value, the filters (so the class column shows beside the
/// families) and a preview text. The field's list keys go to the family list: Enter on a typed part of a name picks the
/// best match, and Down moves the family row, which previews, before Enter picks it. While no family row shows, Enter is
/// the field's: it commits a typed family name and leaves the class column as it was.
#[trial]
fn with_the_class_column_shown_the_field_keys_move_and_pick_in_the_family_list() {
    #[derive(Default)]
    struct Reported {
        picks: Vec<String>,
        previews: Vec<String>,
    }
    let reported = Rc::new(RefCell::new(Reported::default()));
    let seen = Rc::clone(&reported);
    let catalog = catalog_of(&[INTER_REGULAR, epaint_default_fonts::HACK_REGULAR, epaint_default_fonts::UBUNTU_LIGHT]);
    let mut settings = FontPickerSettings::default();
    let filters = Rc::new(RefCell::new(FontFilters::default()));
    let held = Rc::clone(&filters);
    let mut fx = Fixture::new(move |ui| {
        let mut filters = held.borrow_mut();
        let out = FontPicker::new("Font family", Bind::given("Ubuntu".to_owned()), &catalog)
            .settings(Bind::bound(&mut settings))
            .filters(Bind::bound(&mut *filters))
            .preview_text("Sample")
            .show(ui);
        let mut seen = seen.borrow_mut();
        if let Preview::Shows(family) = out.preview {
            seen.previews.push(family);
        }
        seen.picks.extend(out.picked);
    });
    fx.in_room(Room::Window);
    fx.settle();
    let words = FontPickerWords::default();
    let type_in = |fx: &mut Fixture, text: &str| {
        let field = fx.by_label("Font family").expect("the family field");
        fx.click(&field);
        fx.settle();
        fx.type_text(text);
        fx.settle();
    };

    type_in(&mut fx, "Ha");
    assert!(present(&fx, words.all_classes.as_str()), "the class column shows");
    fx.key(Key::Enter, Modifiers::NONE);
    fx.settle();
    assert_eq!(reported.borrow().picks, ["Hack"], "Enter on a partial name picks the best match");

    // "n" matches Inter and Ubuntu.
    type_in(&mut fx, "n");
    reported.borrow_mut().previews.clear();
    fx.key(Key::ArrowDown, Modifiers::NONE);
    fx.settle();
    let keyed = reported.borrow().previews.last().cloned().expect("Down moves the family row, which previews its family");
    assert!(["Inter", "Ubuntu"].contains(&keyed.as_str()), "the row is a family that matches: {keyed}");
    fx.key(Key::Enter, Modifiers::NONE);
    fx.settle();
    assert_eq!(reported.borrow().picks.last(), Some(&keyed), "Enter picks the family row the keys reached");

    // The host's filters list monospaced families only, Hack alone, so the exact name "Inter" matches no row.
    filters.borrow_mut().class = Some(FontClass::Monospace);
    type_in(&mut fx, "Inter");
    assert!(present(&fx, words.all_classes.as_str()), "the class column shows");
    assert!(fx.by_label("Favorite Inter").is_none() && fx.by_label("Favorite Hack").is_none(), "no family row shows");
    fx.key(Key::Enter, Modifiers::NONE);
    fx.settle();
    assert_eq!(reported.borrow().picks.last().map(String::as_str), Some("Inter"), "the field commits the typed name");
    assert_eq!(filters.borrow().class, Some(FontClass::Monospace), "the class column is unchanged");
}

#[trial]
fn escape_discards_the_font_filter_without_picking_or_changing_recents() {
    use craft_behavior::EditEvent;
    use craft_ui::runtime::access::Role;

    let catalog = catalog_of(&[INTER_REGULAR, epaint_default_fonts::HACK_REGULAR]);
    let mut original = FontPickerSettings::default();
    original.recent.push("Inter".to_owned());
    let settings = Rc::new(RefCell::new(original.clone()));
    let family = Rc::new(RefCell::new(String::from("Inter")));
    let commits = Rc::new(RefCell::new(Vec::new()));
    let (held, prefs, recorded) = (Rc::clone(&family), Rc::clone(&settings), Rc::clone(&commits));
    let mut fx = Fixture::new(move |ui| {
        let out =
            FontPicker::new("Font family", Bind::bound(&mut *held.borrow_mut()), &catalog).settings(Bind::bound(&mut *prefs.borrow_mut())).show(ui);
        recorded.borrow_mut().extend(out.edit.events.iter().filter_map(|event| match event {
            EditEvent::Set { after, .. } | EditEvent::Commit { after, .. } => Some(after.clone()),
            _ => None,
        }));
    });
    fx.in_room(Room::Window);
    fx.settle();
    let field = |fx: &Fixture| fx.by_role(Role::COMBO_BOX).into_iter().next().expect("the font family field");
    let shows = |fx: &Fixture, text: &str| {
        let rect = field(fx).rect;
        fx.texts().iter().any(|painted| rect.contains_rect(painted.rect) && painted.text == text)
    };
    for query in ["Ha", "Hack"] {
        fx.click(&field(&fx));
        fx.settle();
        fx.type_text(query);
        fx.settle();
        assert!(shows(&fx, query), "the field is showing its draft");
        assert!(fx.by_label("Favorite Hack").is_some(), "the list is filtered to Hack");
        assert!(fx.by_label("Favorite Inter").is_none(), "Inter is filtered out");

        fx.key(Key::Escape, Modifiers::NONE);
        fx.settle();
        assert!(shows(&fx, "Inter"), "Escape restores the painted family name");
        assert!(!shows(&fx, query), "the draft does not outlive the list");
        assert!(fx.by_label("Favorite Hack").is_none(), "Escape closes the list");
        assert_eq!(*family.borrow(), "Inter");
        assert_eq!(*settings.borrow(), original);
        assert!(commits.borrow().is_empty(), "Escape commits no family");
    }

    let chevron = fx.by_label(FontPickerWords::default().list.as_str()).expect("the chevron");
    fx.click(&chevron);
    fx.settle();
    assert!(fx.by_label("Favorite Inter").is_some() && fx.by_label("Favorite Hack").is_some(), "the reopened list is unfiltered");
    fx.click(&fx.by_label("Hack").expect("the Hack row can still be picked"));
    fx.settle();
    assert_eq!(*family.borrow(), "Hack");
    assert_eq!(*commits.borrow(), ["Hack"]);
    assert_eq!(settings.borrow().recent.first().map(String::as_str), Some("Hack"));
}

#[trial]
fn escape_restores_the_selected_family_after_keyboard_font_preview() {
    for more_typing in [false, true] {
        let catalog = catalog_of(&[INTER_REGULAR, epaint_default_fonts::HACK_REGULAR, epaint_default_fonts::UBUNTU_LIGHT]);
        let (mut fx, seen) = rig_with(catalog, vec![], FontPickerSettings::default(), Some(FontFilters::default()));
        let original = String::from("Ubuntu");
        seen.borrow_mut().family = original.clone();
        fx.settle();
        let field = |fx: &Fixture| fx.by_label("Font family").expect("the family field");
        let shows = |fx: &Fixture, text: &str| {
            let rect = field(fx).rect;
            fx.texts().iter().any(|painted| rect.contains_rect(painted.rect) && painted.text == text)
        };
        fx.click(&field(&fx));
        fx.settle();
        // Two matches let Down move the lead instead of stepping past the only row.
        fx.type_text("n");
        fx.settle();
        assert!(fx.by_label("Favorite Inter").is_some() && fx.by_label("Favorite Ubuntu").is_some());
        assert_eq!(seen.borrow().preview, None, "typing has not previewed a family");

        fx.key(Key::ArrowDown, Modifiers::NONE);
        fx.settle();
        assert!(matches!(seen.borrow().preview.as_deref(), Some("Inter" | "Ubuntu")), "Down previews a matching family");
        assert!(shows(&fx, "n"));
        if more_typing {
            fx.type_text("te");
            fx.settle();
            assert!(shows(&fx, "nte"), "typing continues in the same draft after Down");
            assert!(fx.by_label("Favorite Inter").is_some());
            assert!(fx.by_label("Favorite Ubuntu").is_none());
        }

        fx.key(Key::Escape, Modifiers::NONE);
        fx.settle();
        assert_eq!(seen.borrow().preview, None);
        assert_eq!(seen.borrow().family, original);
        assert!(seen.borrow().picks.is_empty());
        assert!(shows(&fx, &original), "the first Escape restores the family name, more_typing={more_typing}");
        assert!(fx.by_label("Favorite Inter").is_none(), "the first Escape closes the list");
    }
}

/// A real picker plus a following keyboard stop, with the opt-in varied independently of its value.
fn escape_focus_rig(on: bool, room: Room) -> (Fixture, Rc<RefCell<Seen>>) {
    let catalog = catalog_of(&[INTER_REGULAR, epaint_default_fonts::HACK_REGULAR]);
    let seen = Rc::new(RefCell::new(Seen { family: "Inter".into(), ..Seen::default() }));
    let shown = seen.clone();
    let mut fx = Fixture::new(move |ui| {
        let mut seen = shown.borrow_mut();
        let out = FontPicker::new("Font family", Bind::bound(&mut seen.family), &catalog).escape_leaves(on).show(ui);
        seen.id = Some(out.edit.response.id);
        if let Some(family) = out.picked {
            seen.picks.push((family, out.picked_style));
        }
        craft_ui::buttons::Button::new("Following control").show(ui);
    });
    fx.in_room(room).settle();
    (fx, seen)
}

fn picker_has_focus(fx: &Fixture, seen: &Rc<RefCell<Seen>>) -> bool {
    seen.borrow().id.is_some_and(|id| craft_ui::runtime::focus::has(fx.ctx(), id))
}

fn family_shows(fx: &Fixture, text: &str) -> bool {
    let rect = fx.by_label("Font family").expect("the family field").rect;
    fx.texts().iter().any(|painted| rect.contains_rect(painted.rect) && painted.text == text)
}

#[trial]
fn opted_in_font_escape_restores_filter_and_leaves_both_open_and_closed_field_focus() {
    for closed in [false, true] {
        let (mut fx, seen) = escape_focus_rig(true, Room::Window);
        fx.click(&fx.by_label("Font family").expect("the field")).settle();
        if closed {
            // A normal choice closes the popup but returns key focus to its family field.
            fx.click(&fx.by_label("Hack").expect("a normal family row")).settle();
            assert_eq!(seen.borrow().family, "Hack");
        } else {
            fx.type_text("qzz").settle();
            assert!(family_shows(&fx, "qzz"));
        }
        assert!(picker_has_focus(&fx, &seen), "the tested Escape starts at the actual family field, closed={closed}");
        let before = seen.borrow().family.clone();
        let picks = seen.borrow().picks.clone();
        fx.key(Key::Escape, Modifiers::NONE).settle();
        assert!(!picker_has_focus(&fx, &seen), "the first Escape leaves, closed={closed}");
        assert!(family_shows(&fx, &before), "the merged filter restoration is retained");
        fx.key(Key::Q, Modifiers::NONE).type_text("q").settle();
        assert!(family_shows(&fx, &before), "the following native Q/text is no longer the field's input");
        assert_eq!(seen.borrow().family, before);
        assert_eq!(seen.borrow().picks, picks, "Escape and the following Q do not choose a family");
    }
}

#[trial]
fn default_font_escape_keeps_focus_in_window_and_dialog_clients() {
    for room in [Room::Window, Room::Dialog] {
        let (mut fx, seen) = escape_focus_rig(false, room);
        fx.click(&fx.by_label("Font family").expect("the field")).type_text("qzz").settle();
        assert!(picker_has_focus(&fx, &seen));
        fx.key(Key::Escape, Modifiers::NONE).settle();
        assert!(picker_has_focus(&fx, &seen), "the default client keeps its existing focus policy");
        assert!(family_shows(&fx, "Inter"));
        assert!(seen.borrow().picks.is_empty());
    }
}

#[trial]
fn default_font_escape_inside_a_real_dialog_closes_only_its_popup_first() {
    use craft_ui::contract::ShowContainer as _;
    use craft_ui::dialog::Dialog;
    use craft_ui::sections::{DialogRole, FooterButton};
    let catalog = catalog_of(&[INTER_REGULAR, epaint_default_fonts::HACK_REGULAR]);
    let family = Rc::new(RefCell::new(String::from("Inter")));
    let open = Rc::new(Cell::new(true));
    let field = Rc::new(Cell::new(None));
    let (shown_family, shown_open, shown_field) = (family.clone(), open.clone(), field.clone());
    let mut fx = Fixture::new(move |ui| {
        if !shown_open.get() {
            return;
        }
        let out = Dialog::new("Font settings").buttons([FooterButton::new("Cancel", DialogRole::Cancel)]).show(ui, |ui, _| {
            let out = FontPicker::new("Font family", Bind::bound(&mut *shown_family.borrow_mut()), &catalog).show(ui);
            shown_field.set(Some(out.edit.response.id));
        });
        if out.closed.is_some() {
            shown_open.set(false);
        }
    });
    fx.settle();
    fx.click(&fx.by_label("Font family").expect("the dialog's family field")).type_text("qzz").settle();
    fx.key(Key::Escape, Modifiers::NONE).settle();
    assert!(open.get(), "the first Escape dismisses only the font popup");
    assert!(field.get().is_some_and(|id| craft_ui::runtime::focus::has(fx.ctx(), id)), "the default dialog field retains focus");
    assert!(family_shows(&fx, "Inter"));
    assert_eq!(*family.borrow(), "Inter");
    fx.key(Key::Escape, Modifiers::NONE).settle();
    assert!(!open.get(), "the next Escape still reaches normal dialog Cancel");
}

#[trial]
fn opted_in_font_escape_policy_leaves_enter_and_tab_traversal_unchanged() {
    let (mut fx, seen) = escape_focus_rig(true, Room::Window);
    fx.click(&fx.by_label("Font family").expect("the field")).type_text("Hack").settle();
    fx.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(seen.borrow().family, "Hack");
    assert!(picker_has_focus(&fx, &seen), "Enter retains the existing font-picker behavior");
    fx.key(Key::Tab, Modifiers::NONE).settle();
    assert!(!picker_has_focus(&fx, &seen));
    assert!(craft_ui::runtime::focus::has_any(fx.ctx()), "Tab moves to a following stop instead of dropping focus");
}

#[trial]
fn opted_in_font_escape_during_ime_keeps_composition_focus_and_family() {
    let (mut fx, seen) = escape_focus_rig(true, Room::Window);
    fx.click(&fx.by_label("Font family").expect("the field")).settle();
    fx.frame(vec![Event::Ime(egui::ImeEvent::Preedit { text: "n".into(), active_range_chars: None })]);
    assert!(picker_has_focus(&fx, &seen));
    fx.key(Key::Escape, Modifiers::NONE).settle();
    assert!(picker_has_focus(&fx, &seen), "the composition owns the first Escape");
    assert_eq!(seen.borrow().family, "Inter");
    assert!(seen.borrow().picks.is_empty());
}

/// A `Plain` picker over `family` with `recent` families, `actions` rows and the face `shown_as`.
fn plain_rig(
    catalog: Arc<Catalog>,
    family: &str,
    recent: &[&str],
    actions: Vec<Label>,
    shown_as: Option<&'static str>,
) -> (Fixture, Rc<RefCell<Seen>>) {
    let seen = Rc::new(RefCell::new(Seen { family: family.to_owned(), ..Seen::default() }));
    let shown = Rc::clone(&seen);
    let mut settings = FontPickerSettings::default();
    settings.recent = recent.iter().map(|family| (*family).to_owned()).collect();
    let mut fx = Fixture::new(move |ui| {
        let mut seen = shown.borrow_mut();
        let mut picker = FontPicker::new("Font family", Bind::bound(&mut seen.family), &catalog)
            .settings(Bind::bound(&mut settings))
            .kind(FontPickerKind::Plain)
            .actions(&actions)
            .advice(if actions.is_empty() { MissingAdvice::None } else { MissingAdvice::AddFont });
        if let Some(face) = shown_as {
            picker = picker.shown_as(face);
        }
        let out = picker.show(ui);
        seen.id = Some(out.edit.response.id);
        if let Some(family) = out.picked {
            seen.picks.push((family, out.picked_style));
        }
        seen.actions.extend(out.action);
    });
    fx.in_room(Room::Window);
    fx.settle();
    (fx, seen)
}

#[trial]
fn a_plain_box_commits_an_unknown_typed_name_lists_recents_first_and_again_after_a_cleared_query() {
    let catalog = catalog_of(&[INTER_REGULAR, epaint_default_fonts::HACK_REGULAR]);
    let (mut fx, seen) = plain_rig(catalog, "Inter", &["Hack"], vec![], None);
    let words = FontPickerWords::default();
    let (recently, all) = (words.recently_used.as_str(), words.all_fonts.as_str());
    open(&mut fx);
    assert!(present(&fx, recently), "the recents have their heading");
    assert!(present(&fx, all), "the families have theirs");
    fx.key(Key::Escape, Modifiers::NONE);
    fx.settle();

    let field = fx.by_label("Font family").expect("the family field");
    // Unfocus after Escape so the click below is a focusing click that selects all text in Plain mode.
    fx.click_at(field.rect.right_center() + egui::vec2(20.0, 0.0));
    fx.settle();
    fx.click(&field);
    fx.settle();
    fx.type_text("x");
    fx.settle();
    assert!(!present(&fx, recently), "a query lists its matches only");
    fx.key(Key::Backspace, Modifiers::NONE);
    fx.settle();
    assert!(present(&fx, recently), "a cleared query lists the recents again");

    fx.type_text("Zapfino");
    fx.settle();
    fx.key(Key::Enter, Modifiers::NONE);
    fx.settle();
    assert_eq!(seen.borrow().family, "Zapfino", "a name that is no family is applied as typed");
    assert_eq!(seen.borrow().picks.last().map(|(picked, _)| picked.as_str()), Some("Zapfino"));
}

#[trial]
fn clicking_the_font_field_selects_all_without_opening_dropdown_and_chevron_toggles() {
    let catalog = catalog_of(&[INTER_REGULAR, epaint_default_fonts::HACK_REGULAR]);
    let (mut fx, _seen) = plain_rig(catalog, "Inter", &["Hack"], vec![], None);
    let words = FontPickerWords::default();
    let (recently, all) = (words.recently_used.as_str(), words.all_fonts.as_str());

    // 1. Clicking the text field focuses and selects all text without opening the dropdown popup
    let field = fx.by_label("Font family").expect("the family field");
    fx.click(&field);
    fx.settle();
    assert!(!present(&fx, recently), "recently used fonts do not open on field click");
    assert!(!present(&fx, all), "all fonts do not open on field click");

    // 2. Typing in the field opens the dropdown filtered on matches
    fx.type_text("Ha");
    fx.settle();
    assert!(present(&fx, "Hack"), "typing in the field opens the dropdown with matches");

    // Pressing Enter commits the typed family and closes the dropdown
    fx.key(Key::Enter, Modifiers::NONE);
    fx.settle();
    fx.frame(vec![]);
    fx.settle();
    assert!(!present(&fx, all), "committing typed query closes the dropdown");

    // 3. Clicking the dropdown arrow (chevron) toggles the dropdown list open
    let chevron = fx.by_label(words.list.as_str()).expect("the chevron button");
    fx.click(&chevron);
    fx.settle();
    assert!(present(&fx, recently), "recently used fonts show up on chevron click");
    assert!(present(&fx, all), "all fonts show up on chevron click");

    // 4. Clicking inside the field while already open keeps dropdown open
    let field = fx.by_label("Font family").expect("the family field");
    fx.click(&field);
    fx.settle();
    assert!(present(&fx, all), "dropdown remains open on click inside field");

    // 5. Clicking the chevron button again toggles the dropdown closed
    let chevron = fx.by_label(words.list.as_str()).expect("the chevron button");
    fx.click(&chevron);
    fx.settle();
    fx.frame(vec![]);
    fx.settle();
    assert!(!present(&fx, all), "dropdown closes on chevron click toggle");
}

/// A plain box whose name click opens the list (a slide editor's font box) opens it on the first click on the name,
/// with the name selected so typing replaces it; the default plain box does not.
#[trial]
fn a_plain_box_that_opens_on_a_name_click_opens_the_list_and_selects_the_name() {
    let words = FontPickerWords::default();
    let all = words.all_fonts.as_str().to_owned();
    let open_after_click = |name_click: NameClick| {
        let catalog = catalog_of(&[INTER_REGULAR, epaint_default_fonts::HACK_REGULAR]);
        let family = Rc::new(RefCell::new(String::from("Inter")));
        let shown = Rc::clone(&family);
        let mut fx = Fixture::new(move |ui| {
            FontPicker::new("Font family", Bind::bound(&mut *shown.borrow_mut()), &catalog)
                .kind(FontPickerKind::Plain)
                .name_click(name_click)
                .show(ui);
        });
        fx.in_room(Room::Window);
        fx.settle();
        let field = fx.by_label("Font family").expect("the family field");
        fx.click(&field);
        fx.settle();
        let open = present(&fx, &all);
        fx.type_text("Ha");
        fx.settle();
        (open, fx)
    };
    let (default_open, _) = open_after_click(NameClick::ByKind);
    assert!(!default_open, "the default plain box opens nothing on a name click");
    let (open, fx) = open_after_click(NameClick::OpensList);
    assert!(open, "a name click opens the list");
    assert!(present(&fx, "Hack"), "typing replaces the selected name and filters the list to it");
}

/// An accessibility Click on the name (what a screen reader or an automation client sends) is a click on it: the box
/// that opens on a name click opens its list, with the name selected so typing replaces it.
#[trial]
fn an_access_click_on_the_name_opens_the_list_as_a_pointer_click_does() {
    let words = FontPickerWords::default();
    let all = words.all_fonts.as_str().to_owned();
    let catalog = catalog_of(&[INTER_REGULAR, epaint_default_fonts::HACK_REGULAR]);
    let family = Rc::new(RefCell::new(String::from("Inter")));
    let shown = Rc::clone(&family);
    let mut fx = Fixture::new(move |ui| {
        FontPicker::new("Font family", Bind::bound(&mut *shown.borrow_mut()), &catalog)
            .kind(FontPickerKind::Plain)
            .name_click(NameClick::OpensList)
            .show(ui);
    });
    fx.in_room(Room::Window);
    fx.settle();
    let field = fx.by_label("Font family").expect("the family field");
    fx.access(AccessActionKind::Click, &field).settle();
    assert!(present(&fx, &all), "an access Click on the name opens the list");
    fx.type_text("Ha");
    fx.settle();
    assert!(present(&fx, "Hack"), "typing replaces the selected name and filters the list to it");
}

#[trial]
fn clicking_the_focused_plain_box_places_caret_instead_of_selecting_all() {
    let catalog = catalog_of(&[INTER_REGULAR, epaint_default_fonts::HACK_REGULAR]);
    let (mut fx, _seen) = plain_rig(catalog, "Inter", &["Hack"], vec![], None);
    let field = fx.by_label("Font family").expect("the family field");

    // 1. The first click gives the field focus and selects all text
    fx.click(&field);
    fx.settle();

    // 2. Clicking again after double-click interval places the caret before the "I" without re-selecting all
    fx.advance(1.0);
    fx.click_at(field.rect.left_center() + egui::vec2(6.0, 0.0));
    fx.settle();

    // 3. Typing "Ha" inserts before "Inter" producing "HaInter" rather than replacing the text with "Ha"
    fx.type_text("Ha");
    fx.settle();
    assert!(present(&fx, "HaInter"), "typing inserts at placed caret before the existing family name");
    assert!(!present(&fx, "Hack"), "Hack is not suggested because draft is HaInter, not Ha");
}

#[trial]
fn an_action_row_is_reported_not_committed_and_a_missing_family_shows_the_note_naming_the_face() {
    let words = MissingFontsWords::default();
    let note = format!("{} {}", words.shown_as.fill(&[("family", "Gotham"), ("face", "Inter")]), words.add_font.as_str());
    let note = note.as_str();
    let (mut fx, seen) = plain_rig(catalog_of(&[INTER_REGULAR]), "Gotham", &[], vec![Label::from("Add Font…")], Some("Inter"));
    // The note is the tooltip of the field's warning mark, so it shows once the pointer rests on the mark.
    let picker = seen.borrow().id.expect("the picker");
    let mark = fx.part_rect(picker, PartKey::new("missing")).expect("the field carries a mark while the family is not installed");
    assert!(!present(&fx, note), "the note waits for a rest on the mark");
    fx.frame(vec![moved(mark.center())]);
    fx.advance(DELAY);
    fx.settle();
    assert!(present(&fx, note), "a rest on the mark shows the note");
    open(&mut fx);
    let action = fx.by_label("Add Font…").expect("the action row");
    fx.click(&action);
    fx.settle();
    assert_eq!(seen.borrow().actions, [0], "the action is reported by its index");
    assert_eq!(seen.borrow().family, "Gotham", "an action leaves the family");
    assert!(seen.borrow().picks.is_empty(), "and picks nothing");

    let (fx, seen) = plain_rig(catalog_of(&[INTER_REGULAR]), "Inter", &[], vec![Label::from("Add Font…")], Some("Inter"));
    let picker = seen.borrow().id.expect("the picker");
    assert!(fx.part_rect(picker, PartKey::new("missing")).is_none(), "an installed family has no mark");
}

/// The width of a plain picker over `family`, in a ribbon group's place or not.
fn picker_width(family: &'static str, ribbon: bool) -> f32 {
    let catalog = catalog_of(&[INTER_REGULAR]);
    let mut fx = Fixture::new(move |ui| {
        let mut family = family.to_owned();
        let mut show = |ui: &mut egui::Ui| {
            let _ = FontPicker::new("Font family", Bind::bound(&mut family), &catalog).kind(FontPickerKind::Plain).show(ui);
        };
        if ribbon {
            with_env(
                ui,
                |overrides| {
                    overrides.values.set(ControlPlace::Ribbon);
                },
                show,
            );
        } else {
            show(ui);
        }
    });
    fx.in_room(Room::Window);
    fx.settle();
    fx.by_label("Font family").expect("the picker").rect.width()
}

/// In a ribbon the font box is held at the small field length, narrower than in a form, and keeps its width whichever
/// family it shows.
#[trial]
fn a_ribbons_font_box_is_short_and_keeps_its_width() {
    let (ribbon, standard) = (picker_width("Inter", true), picker_width("Inter", false));
    assert!(ribbon < standard - 0.5, "the ribbon's font box is narrower: {ribbon} against {standard}");
    let length = craft_ui::testing::style::tokens(craft_theme::Mode::Light, craft_theme::Contrast::Standard).size.length.field.sm;
    assert!((ribbon - length).abs() < 0.5, "the ribbon's font box is the small field length {length}: {ribbon}");
    let long = picker_width("Source Sans Pro Semibold Condensed Extra", true);
    assert!((long - ribbon).abs() < 0.5, "a long family name leaves its width: {long} against {ribbon}");
}

/// In a toolbar (`InBar`) or when `compact` is set, the font box is held at the small field length,
/// narrower than in a form, and keeps its width whichever family it shows.
#[trial]
fn a_bars_font_box_is_short_and_keeps_its_width() {
    let bar_width = |family: &'static str, in_bar: bool, compact: bool| {
        let catalog = catalog_of(&[INTER_REGULAR]);
        let mut fx = Fixture::new(move |ui| {
            let mut family = family.to_owned();
            let mut show = |ui: &mut egui::Ui| {
                let mut picker = FontPicker::new("Font family", Bind::bound(&mut family), &catalog).kind(FontPickerKind::Plain);
                if compact {
                    picker = picker.compact(true);
                }
                let _ = picker.show(ui);
            };
            if in_bar {
                with_env(
                    ui,
                    |overrides| {
                        overrides.values.set(craft_ui::contract::InBar(true));
                    },
                    show,
                );
            } else {
                show(ui);
            }
        });
        fx.in_room(Room::Window);
        fx.settle();
        fx.by_label("Font family").expect("the picker").rect.width()
    };
    let standard = bar_width("Inter", false, false);
    let bar = bar_width("Inter", true, false);
    let opt_in = bar_width("Inter", false, true);
    assert!(bar < standard - 0.5, "the bar's font box is narrower: {bar} against {standard}");
    assert!((bar - opt_in).abs() < 0.5, "the opt-in compact picker matches the bar picker: {opt_in} against {bar}");
    let length = craft_ui::testing::style::tokens(craft_theme::Mode::Light, craft_theme::Contrast::Standard).size.length.field.sm;
    assert!((bar - length).abs() < 0.5, "the bar's font box is the small field length {length}: {bar}");
    let long = bar_width("Source Sans Pro Semibold Condensed Extra", true, false);
    assert!((long - bar).abs() < 0.5, "a long family name leaves its width in a bar: {long} against {bar}");
}

/// A caller can widen or narrow the closed font box in a bar without changing its family,
/// losing its chevron or leaving a stale width when the caller clears the request.
#[trial]
fn a_font_picker_honours_its_callers_width_in_a_bar() {
    let catalog = catalog_of(&[INTER_REGULAR]);
    let requested = Rc::new(Cell::new(None::<u16>));
    let width = Rc::clone(&requested);
    let family = Rc::new(RefCell::new("Inter".to_owned()));
    let shown = Rc::clone(&family);
    let picker_id = Rc::new(Cell::new(None::<egui::Id>));
    let id = Rc::clone(&picker_id);
    // The width of a text field asked for the same count of characters, outside the bar: what the picker is held at.
    let reference = Rc::new(Cell::new(0.0f32));
    let held = Rc::clone(&reference);

    let mut fx = Fixture::new(move |ui| {
        let mut text = String::new();
        let chars = width.get().unwrap_or(0);
        held.set(craft_ui::text::TextField::new("Reference", Bind::bound(&mut text)).width_chars(chars).show(ui).response.rect.width());
        with_env(
            ui,
            |overrides| {
                overrides.values.set(craft_ui::contract::InBar(true));
            },
            |ui| {
                let mut family = shown.borrow_mut();
                let mut picker = FontPicker::new("Font family", Bind::bound(&mut *family), &catalog).kind(FontPickerKind::Plain);
                if let Some(chars) = width.get() {
                    picker = picker.width_chars(chars);
                }
                let out = picker.show(ui);
                id.set(Some(out.edit.response.id));
            },
        );
    });

    fx.in_room(Room::Window);
    fx.settle();

    let measured = |fx: &Fixture| {
        let field = fx.by_label("Font family").expect("the font box");
        let chevron = fx.part_rect(picker_id.get().expect("the picker"), PartKey::new("chevron")).expect("the dropdown chevron");
        assert!(field.rect.contains_rect(chevron) && chevron.width() > 0.0, "the dropdown chevron stays inside the field");
        field.rect.width()
    };

    let tokens = craft_ui::testing::style::tokens(craft_theme::Mode::Light, craft_theme::Contrast::Standard);
    let compact = tokens.size.length.field.sm;
    let short = tokens.size.length.short;

    let default = measured(&fx);
    assert!((default - compact).abs() < 0.5, "a bar's font box keeps the compact width without a request: {default} against {compact}");

    requested.set(Some(40));
    fx.settle();
    let wide = measured(&fx);
    assert!((wide - reference.get()).abs() < 0.5, "the request sets the width of that many characters: {wide} against {}", reference.get());
    assert!(wide > default + 0.5, "a long request widens the box: {wide} against {default}");

    requested.set(Some(60));
    fx.settle();
    let wider = measured(&fx);
    assert!(wider > wide + 0.5, "a longer request widens it further: {wider} against {wide}");

    requested.set(Some(1));
    fx.settle();
    let narrow = measured(&fx);
    assert!(narrow < default - 0.5, "a short request narrows the box: {narrow} against {default}");
    assert!((narrow - short).abs() < 0.5, "a request below the shortest field length holds the box at it: {narrow} against {short}");

    *family.borrow_mut() = "Source Sans Pro Semibold Condensed Extra".to_owned();
    fx.settle();
    assert!((measured(&fx) - narrow).abs() < 0.5, "a long family name keeps the requested width");

    requested.set(Some(40));
    fx.settle();
    assert!((measured(&fx) - wide).abs() < 0.5, "a new width is reflected after a previous width");

    requested.set(Some(0));
    fx.settle();
    assert!((measured(&fx) - default).abs() < 0.5, "a request of no characters restores the default");

    requested.set(Some(40));
    fx.settle();
    requested.set(None);
    fx.settle();
    assert!((measured(&fx) - default).abs() < 0.5, "omitting the width restores the default");
}

/// A caller's preferred width yields to a constrained ribbon row, while even a
/// very small request leaves room for the missing-font mark and chevron.
#[trial]
fn a_font_picker_width_preserves_adornments_when_room_is_short() {
    use craft_ui::contract::ShowContainer as _;

    let catalog = catalog_of(&[INTER_REGULAR]);
    let requested = Rc::new(Cell::new(50u16));
    let width = Rc::clone(&requested);
    let squeezed = Rc::new(Cell::new(false));
    let squeeze = Rc::clone(&squeezed);
    let picker_id = Rc::new(Cell::new(None::<egui::Id>));
    let id = Rc::clone(&picker_id);
    // The width of a text field asked for the same count of characters: what the picker is held at.
    let reference = Rc::new(Cell::new(0.0f32));
    let held = Rc::clone(&reference);
    let mut family = "Gotham".to_owned();

    let mut fx = Fixture::new(move |ui| {
        with_env(
            ui,
            |overrides| {
                overrides.values.set(ControlPlace::Ribbon);
            },
            |ui| {
                // Leave enough room for the field's minimum geometry,
                // but less than the caller's preferred width.
                let rest = (ui.available_width() - 180.0).max(0.0);
                craft_ui::layout_components::Row::new().show(ui, |ui, _| {
                    let out = FontPicker::new("Font family", Bind::bound(&mut family), &catalog)
                        .kind(FontPickerKind::Plain)
                        .shown_as("Inter")
                        .width_chars(width.get())
                        .show(ui);
                    id.set(Some(out.edit.response.id));

                    if squeeze.get() {
                        craft_ui::testing::layout::Block::new(egui::Vec2::new(rest, 20.0)).show(ui);
                    }
                });
            },
        );
        // After the picker, so the keyboard reaches the picker first.
        let mut text = String::new();
        held.set(craft_ui::text::TextField::new("Reference", Bind::bound(&mut text)).width_chars(width.get()).show(ui).response.rect.width());
    });

    fx.in_room(Room::Window);
    fx.settle();

    let measured = |fx: &Fixture| {
        let field = fx.by_label("Font family").expect("the accessible font box");
        let id = picker_id.get().expect("the picker");
        let warning = fx.part_rect(id, PartKey::new("missing")).expect("the missing-font mark");
        let chevron = fx.part_rect(id, PartKey::new("chevron")).expect("the dropdown chevron");

        assert!(field.rect.contains_rect(warning), "the warning stays inside the field");
        assert!(field.rect.contains_rect(chevron), "the chevron stays inside the field");
        assert!(warning.width() > 0.0 && chevron.width() > 0.0, "both adornments keep their width");
        assert!(warning.max.x <= chevron.min.x || chevron.max.x <= warning.min.x, "the warning and chevron do not overlap");

        field.rect.width()
    };

    let roomy = measured(&fx);
    assert!((roomy - reference.get()).abs() < 0.5, "the requested width is honoured: {roomy} against {}", reference.get());

    squeezed.set(true);
    fx.settle();
    let narrow = measured(&fx);
    assert!(narrow < roomy - 0.5 && narrow <= 180.5, "the ribbon narrows the field within the available room: {narrow} against {roomy}");

    squeezed.set(false);
    fx.settle();
    assert!((measured(&fx) - roomy).abs() < 0.5, "the preferred width returns when room returns");

    requested.set(1);
    fx.settle();
    let tiny = measured(&fx);
    let short = craft_ui::testing::style::tokens(craft_theme::Mode::Light, craft_theme::Contrast::Standard).size.length.short;
    assert!(tiny > 1.0 && tiny < roomy, "an impractically small request respects the field minimum: {tiny}");
    assert!((tiny - short).abs() < 0.5, "a request below the shortest field length holds the field at it: {tiny} against {short}");

    let field = fx.by_role(craft_ui::runtime::access::Role::COMBO_BOX).into_iter().next().expect("the picker retains its combo-box role");

    assert_eq!(fx.tree().value_of(field.node), Some("Gotham"), "the accessible family is unchanged");

    requested.set(50);
    fx.settle();
    open(&mut fx);
    assert!(present(&fx, "Inter"), "the picker still opens its font list by keyboard");
}

/// The width of a plain picker over "Inter" in a ribbon group's place, in a row beside a block that leaves it 60 pt of
/// the window, so the row shrinks it to its least.
fn squeezed_ribbon_picker_width() -> f32 {
    use craft_ui::contract::ShowContainer as _;
    let catalog = catalog_of(&[INTER_REGULAR]);
    let mut fx = Fixture::new(move |ui| {
        let mut family = "Inter".to_owned();
        with_env(
            ui,
            |overrides| {
                overrides.values.set(ControlPlace::Ribbon);
            },
            |ui| {
                let rest = ui.available_width() - 60.0;
                craft_ui::layout_components::Row::new().show(ui, |ui, _| {
                    let _ = FontPicker::new("Font family", Bind::bound(&mut family), &catalog).kind(FontPickerKind::Plain).show(ui);
                    craft_ui::testing::layout::Block::new(egui::Vec2::new(rest, 20.0)).show(ui);
                });
            },
        );
    });
    fx.in_room(Room::Window);
    fx.settle();
    fx.by_label("Font family").expect("the picker").rect.width()
}

/// A ribbon row that lacks room narrows its font box no further than its least: a name field the short field length
/// (`size.length.short`) wide, about the old ribbon's font name, plus its menu arrow; never to an arrow alone.
#[trial]
fn a_squeezed_ribbon_font_box_keeps_a_short_fields_name() {
    let squeezed = squeezed_ribbon_picker_width();
    let short = craft_ui::testing::style::tokens(craft_theme::Mode::Light, craft_theme::Contrast::Standard).size.length.short;
    assert!(squeezed > short, "the squeezed font box keeps a name field {short} wide and its arrow: {squeezed}");
    assert!(squeezed <= picker_width("Inter", true) + 0.5, "and is no wider than where the room allows");
}

/// A field outside a ribbon narrows to its least as a text field and a combo box do, its menu arrow's room, so a row
/// too short for its name (a property row's value column) keeps it in the room left beside the other parts, the start
/// of the name showing.
#[trial]
fn a_squeezed_font_field_stays_in_the_room_its_row_leaves() {
    use craft_ui::contract::ShowContainer as _;
    const LEFT: f32 = 60.0;
    let catalog = catalog_of(&[INTER_REGULAR]);
    let mut fx = Fixture::new(move |ui| {
        let mut family = "Inter".to_owned();
        let rest = ui.available_width() - LEFT;
        craft_ui::layout_components::Row::new().show(ui, |ui, _| {
            craft_ui::testing::layout::Block::new(egui::Vec2::new(rest, 20.0)).show(ui);
            let _ = FontPicker::new("Font family", Bind::bound(&mut family), &catalog).show(ui);
        });
    });
    fx.in_room(Room::Window);
    fx.settle();
    let short = craft_ui::testing::style::tokens(craft_theme::Mode::Light, craft_theme::Contrast::Standard).size.length.short;
    let window = fx.ctx().content_rect();
    let picker = fx.by_label("Font family").expect("the picker").rect;
    assert!(LEFT < short, "the row leaves less than a short field");
    assert!(picker.right() <= window.right() + 0.5, "the field stays inside its row: {picker:?} in {window:?}");
    assert!(picker.width() > 0.0 && picker.width() < short, "it narrows past a short field to the room it is left: {}", picker.width());
}

/// The family data builds of the last frame.
fn family_builds(fx: &Fixture) -> u32 {
    last_frame_derived_builds(fx.ctx()).iter().map(|(_, builds)| builds).sum()
}

#[trial]
fn the_family_data_builds_when_the_catalog_changes_and_not_while_it_is_idle() {
    let catalog = catalog_of(&[INTER_REGULAR]);
    let (mut fx, _) = rig(Arc::clone(&catalog), vec![]);
    open(&mut fx);
    fx.frame(vec![]);
    assert_eq!(family_builds(&fx), 0, "an idle open list builds nothing");
    catalog.add_bytes(INTER_SEMIBOLD.to_vec(), Source::Bundled, &Limits::default()).expect("a font file");
    fx.frame(vec![]);
    assert_eq!(family_builds(&fx), 1, "a changed catalog builds the data once, whatever reads it");
}

#[trial]
fn a_picker_handed_another_catalog_at_the_same_generation_builds_its_family_data_once() {
    let (one, two) = (catalog_of(&[INTER_REGULAR]), catalog_of(&[INTER_REGULAR]));
    assert_eq!(one.generation(), two.generation(), "the two catalogs count alike");
    assert_ne!(one.id(), two.id());
    let shown = Rc::new(RefCell::new(Arc::clone(&one)));
    let held = Rc::clone(&shown);
    let mut family = String::new();
    let mut fx = Fixture::new(move |ui| {
        let catalog = Arc::clone(&held.borrow());
        FontPicker::new("Font family", Bind::bound(&mut family), &catalog).show(ui);
    });
    fx.in_room(Room::Window);
    fx.settle();
    open(&mut fx);
    fx.frame(vec![]);
    assert_eq!(family_builds(&fx), 0, "the first catalog's data is kept");
    *shown.borrow_mut() = Arc::clone(&two);
    fx.frame(vec![]);
    assert_eq!(family_builds(&fx), 1, "the second catalog builds the data once");
}

/// Every non-transparent vertex colour of textured meshes whose centre falls inside `rect`.
fn mesh_tints(shapes: &[egui::Shape], rect: egui::Rect, out: &mut Vec<egui::Color32>) {
    for shape in shapes {
        match shape {
            egui::Shape::Vec(inner) => mesh_tints(inner, rect, out),
            egui::Shape::Mesh(mesh) if rect.contains(mesh.calc_bounds().center()) => {
                out.extend(mesh.vertices.iter().map(|vertex| vertex.color).filter(|color| color.a() > 0));
            }
            _ => {}
        }
    }
}

/// The painted tint colours of the missing-font warning icon in `mode`/`contrast`, enabled or disabled, together with
/// the theme's `status.warn.solid` (at 3:1 on the well), `text.normal` and `text.disabled` colours.
fn missing_warning_colors(
    mode: craft_theme::Mode,
    contrast: craft_theme::Contrast,
    enabled: bool,
) -> (Vec<egui::Color32>, egui::Color32, egui::Color32, egui::Color32) {
    use craft_ui::contract::Props as _;
    use craft_ui::runtime::env::Env;
    use egui::Color32;
    use std::cell::Cell;

    let catalog = catalog_of(&[INTER_REGULAR]);
    let seen = Rc::new(Cell::new((None, Color32::TRANSPARENT, Color32::TRANSPARENT, Color32::TRANSPARENT)));
    let held = Rc::clone(&seen);
    let mut family = "Gotham".to_owned();
    let mut fx = Fixture::new(move |ui| {
        let color = |[r, g, b, a]: [u8; 4]| Color32::from_rgba_unmultiplied(r, g, b, a);
        let env = Env::of(ui);
        let tokens = &env.tokens.tokens().color;
        let out = FontPicker::new("Font family", Bind::bound(&mut family), &catalog)
            .kind(FontPickerKind::Plain)
            .shown_as("Inter")
            .enabled(enabled)
            .show(ui);
        // The warning ink: the solid, pushed to the non-text minimum on the field's well.
        let warn = craft_theme::ensure_contrast(tokens.status.warn.solid, tokens.surface.sunken, craft_theme::non_text_contrast_min(contrast));
        held.set((Some(out.edit.response.id), color(warn.0), color(tokens.text.normal.0), color(tokens.text.disabled.0)));
    });
    fx.theme(mode, contrast);
    fx.in_room(Room::Window);
    fx.settle();
    let (id, warn_solid, text_normal, text_disabled) = seen.get();
    let picker = id.expect("the picker");
    let mark = fx.part_rect(picker, PartKey::new("missing")).expect("the field carries a mark while the family is not installed");
    let mut tints = Vec::new();
    mesh_tints(&fx.frame_shapes(), mark, &mut tints);
    tints.dedup();
    (tints, warn_solid, text_normal, text_disabled)
}

#[trial]
fn the_missing_font_warning_icon_paints_in_status_warn_solid_and_dims_when_disabled() {
    use craft_theme::{Contrast, Mode};

    for (mode, contrast) in [(Mode::Light, Contrast::Standard), (Mode::Dark, Contrast::Standard), (Mode::Dark, Contrast::High)] {
        let (tints, warn_solid, text_normal, _) = missing_warning_colors(mode, contrast, true);
        assert_ne!(warn_solid, text_normal, "{mode:?} {contrast:?}: warning ink differs from neutral text ink");
        assert!(!tints.is_empty(), "{mode:?} {contrast:?}: the missing-font warning icon paints");
        assert!(
            tints.iter().all(|tint| *tint == warn_solid),
            "{mode:?} {contrast:?}: the warning icon paints in status.warn.solid {warn_solid:?}, not {tints:?}"
        );
    }

    let (tints, warn_solid, _, text_disabled) = missing_warning_colors(Mode::Dark, Contrast::Standard, false);
    assert_ne!(text_disabled, warn_solid, "disabled ink differs from warning ink");
    assert!(!tints.is_empty(), "a disabled picker still paints its warning icon");
    assert!(
        tints.iter().all(|tint| *tint == text_disabled),
        "a disabled picker paints its warning icon in text.disabled {text_disabled:?}, not {tints:?}"
    );
}

/// Under a right-to-left interface a picker that keeps its axis left to right (`ltr_axis`) paints its warning icon in
/// the mark its tooltip hangs on, as one that mirrors does.
#[trial]
fn the_missing_font_warning_icon_paints_in_its_mark_whichever_axis_the_picker_keeps() {
    use craft_ui::contract::Props as _;
    use craft_ui::runtime::env::Direction;

    for kept in [false, true] {
        let catalog = catalog_of(&[INTER_REGULAR]);
        let seen = Rc::new(Cell::new(None));
        let held = Rc::clone(&seen);
        let mut family = "Gotham".to_owned();
        let mut fx = Fixture::new(move |ui| {
            let env = craft_ui::runtime::env::Env::of(ui);
            let color = &env.tokens.tokens().color;
            let least = craft_theme::non_text_contrast_min(craft_theme::Contrast::Standard);
            let [r, g, b, a] = craft_theme::ensure_contrast(color.status.warn.solid, color.surface.sunken, least).0;
            let picker = FontPicker::new("Font family", Bind::bound(&mut family), &catalog).kind(FontPickerKind::Plain).shown_as("Inter");
            let out = if kept { picker.ltr_axis() } else { picker }.show(ui);
            held.set(Some((out.edit.response.id, egui::Color32::from_rgba_unmultiplied(r, g, b, a))));
        });
        fx.theme(craft_theme::Mode::Light, craft_theme::Contrast::Standard);
        fx.direction(Direction::Rtl).in_room(Room::Window);
        fx.settle();
        let (picker, warn) = seen.get().expect("the picker");
        let mark = fx.part_rect(picker, PartKey::new("missing")).expect("the field carries a mark while the family is not installed");
        let mut tints = Vec::new();
        mesh_tints(&fx.frame_shapes(), mark, &mut tints);
        assert!(!tints.is_empty(), "kept: {kept}: an icon paints in the mark {mark:?}");
        assert!(tints.iter().all(|tint| *tint == warn), "kept: {kept}: the icon in the mark is the warning in {warn:?}, not {tints:?}");
    }
}

/// The family a wheel turn of one line to the right steps to, from the middle one of three, over a closed picker that
/// keeps its axis left to right when `kept`.
fn wheeled_right(direction: craft_ui::runtime::env::Direction, kept: bool) -> String {
    use craft_ui::contract::Props as _;
    use craft_ui::runtime::env::{WheelScope, with_env};

    let catalog = three_faces();
    let family = Rc::new(RefCell::new(listed(&catalog, &FontFilters::default(), &[])[1].clone()));
    let shown = Rc::clone(&family);
    let mut fx = Fixture::new(move |ui| {
        let mut family = shown.borrow_mut();
        let picker = FontPicker::new("Font family", Bind::bound(&mut *family), &catalog);
        // Value controls take the wheel sideways in this scope.
        with_env(
            ui,
            |set| set.wheel = Some(WheelScope::Directional),
            |ui| {
                let _ = if kept { picker.ltr_axis() } else { picker }.show(ui);
            },
        );
    });
    fx.direction(direction).in_room(Room::Window);
    fx.settle();
    aim_at_field(&mut fx);
    fx.frame(vec![Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: egui::vec2(1.0, 0.0),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
        source: egui::MouseWheelSource::Wheel,
    }]);
    fx.advance(GESTURE_GAP * 2.0).idle(3);
    family.borrow().clone()
}

/// A sideways wheel steps a picker that keeps its axis the way it does under a left-to-right interface, and one that
/// mirrors the other way.
#[trial]
fn a_sideways_wheel_follows_the_order_of_the_pickers_axis() {
    use craft_ui::runtime::env::Direction;

    let all = listed(&three_faces(), &FontFilters::default(), &[]);
    let expected = wheeled_right(Direction::Ltr, false);
    assert_ne!(expected, all[1], "the wheel steps the family");
    assert_eq!(wheeled_right(Direction::Rtl, true), expected, "a picker that keeps its axis");
    let mirrored = wheeled_right(Direction::Rtl, false);
    assert!(mirrored != expected && mirrored != all[1], "a picker that mirrors steps the other way: {mirrored}");
}

/// Texture ids of textured meshes whose centre falls inside `rect`.
fn mesh_textures(shapes: &[egui::Shape], rect: egui::Rect, out: &mut Vec<egui::TextureId>) {
    for shape in shapes {
        match shape {
            egui::Shape::Vec(inner) => mesh_textures(inner, rect, out),
            egui::Shape::Mesh(mesh) if rect.contains(mesh.calc_bounds().center()) => {
                out.push(mesh.texture_id);
            }
            _ => {}
        }
    }
}

#[trial]
fn the_missing_font_warning_icon_is_a_filled_triangle() {
    use std::cell::Cell;

    let catalog = catalog_of(&[INTER_REGULAR]);
    let seen = Rc::new(Cell::new(None));
    let held = Rc::clone(&seen);
    let mut family = "Gotham".to_owned();
    let mut fx = Fixture::new(move |ui| {
        let out = FontPicker::new("Font family", Bind::bound(&mut family), &catalog).kind(FontPickerKind::Plain).shown_as("Inter").show(ui);
        held.set(Some(out.edit.response.id));
    });
    fx.pixels_per_point(2.0);
    fx.record_paint();
    fx.in_room(Room::Window);
    fx.settle();
    let picker = seen.get().expect("the picker");
    let mark = fx.part_rect(picker, PartKey::new("missing")).expect("the field carries a mark while the family is not installed");
    let mut paint = fx.take_paint().expect("recorded paint output");
    let mut textures = Vec::new();
    for clipped in &paint.shapes {
        mesh_textures(std::slice::from_ref(&clipped.shape), mark, &mut textures);
    }
    let texture = *textures.first().expect("the missing-font warning icon paints a texture");
    let image = paint
        .textures_delta
        .set
        .get(&texture)
        .and_then(|deltas| deltas.last())
        .map(|delta| match &delta.image {
            egui::ImageData::Color(color) => color,
        })
        .expect("the warning icon texture was uploaded");
    let [w, h] = image.size;
    let alpha = |fx: f32, fy: f32| {
        let x = ((w as f32 * fx) as usize).min(w - 1);
        let y = ((h as f32 * fy) as usize).min(h - 1);
        image.pixels[y * w + x].a()
    };
    let (left, right, center) = (alpha(0.34, 0.69), alpha(0.66, 0.69), alpha(0.50, 0.48));
    paint.textures_delta.clear();
    assert!(left > 128 && right > 128, "the triangle interior is filled, not an outline (left={left}, right={right}, size={w}x{h})");
    assert!(center < 128, "the exclamation stem stays knocked out inside the filled triangle (center={center})");
}

/// The library picker's family and settings, as the last pass left them.
struct Library {
    family: String,
    settings: FontPickerSettings,
}

/// A library list with Hack as a recent family: the shown picker and the catalog of Inter (two styles) and Hack (one).
fn library_rig(served: Vec<String>) -> (Fixture, Rc<RefCell<Library>>) {
    library_rig_with_host(served, Vec::new())
}

fn library_rig_with_host(served: Vec<String>, host: Vec<HostFontRow>) -> (Fixture, Rc<RefCell<Library>>) {
    let catalog = catalog_of(&[INTER_REGULAR, INTER_SEMIBOLD, epaint_default_fonts::HACK_REGULAR]);
    let mut settings = FontPickerSettings::default();
    settings.recent = vec!["Hack".to_owned()];
    let state = Rc::new(RefCell::new(Library { family: "Inter".to_owned(), settings }));
    let shown = Rc::clone(&state);
    let mut filters = FontFilters::default();
    let mut fx = Fixture::new(move |ui| {
        let mut state = shown.borrow_mut();
        let Library { family, settings } = &mut *state;
        let host_group = [HostFontGroup::new(None, &host)];
        FontPicker::new("Font family", Bind::bound(family), &catalog)
            .settings(Bind::bound(settings))
            .filters(Bind::bound(&mut filters))
            .served(&served)
            .host(if host.is_empty() { &[] } else { &host_group })
            .show(ui);
    });
    fx.in_room(Room::Window);
    fx.settle();
    open(&mut fx);
    (fx, state)
}

/// "أبجد هوز", which neither Inter nor Hack draws.
const ARABIC_TEXT: &str = "\u{623}\u{628}\u{62C}\u{62F} \u{647}\u{648}\u{632}";

/// An open library list over Inter and Hack, with Gotham served, `family` current and `text` as the sample text.
fn sample_rig(family: &'static str, text: &'static str) -> Fixture {
    let catalog = catalog_of(&[INTER_REGULAR, epaint_default_fonts::HACK_REGULAR]);
    let served = vec!["Gotham".to_owned()];
    let mut family = family.to_owned();
    let mut settings = FontPickerSettings::default();
    let mut fx = Fixture::new(move |ui| {
        FontPicker::new("Font family", Bind::bound(&mut family), &catalog)
            .settings(Bind::bound(&mut settings))
            .served(&served)
            .sample_texts(&[SampleText::new("text", "Text", text)])
            .show(ui);
    });
    fx.in_room(Room::Window);
    fx.settle();
    open(&mut fx);
    fx
}

/// Each row has one sample, the picker's sample text, in its own face; a face that lacks the text's letters shows its
/// name instead, in its row and in the banner; and a family without a face shows no sample at all, not the text in the interface face.
#[trial]
fn each_row_samples_the_sample_text_and_a_face_without_it_shows_its_name() {
    let fx = sample_rig("Inter", "Hello");
    for family in ["Inter", "Hack"] {
        assert!(fx.by_label(&format!("{family}: Hello")).is_some(), "{family}'s sample is the sample text");
        assert!(fx.by_label(&format!("{family}: Sample")).is_none(), "{family} has no sample word");
    }

    let fx = sample_rig("Gotham", ARABIC_TEXT);
    assert!(fx.by_label("Font preview: Gotham").is_some(), "the banner shows the served family");
    for family in ["Inter", "Hack"] {
        assert!(fx.by_label(&format!("{family}: {family}")).is_some(), "{family} lacks Arabic: its sample is its name");
    }
    assert!(
        fx.texts().iter().all(|painted| painted.text != ARABIC_TEXT),
        "no face draws the text: neither the rows nor the banner of a family without a face paint it"
    );

    let fx = sample_rig("Inter", ARABIC_TEXT);
    assert!(fx.by_label("Font preview: Inter").is_some(), "the banner shows Inter");
    assert!(
        fx.texts().iter().all(|painted| painted.text != ARABIC_TEXT),
        "the banner of a face without the text's letters shows what its row shows, not the text"
    );
}

/// "אבגד הוז", Hebrew alef to zayin.
const HEBREW_TEXT: &str = "\u{5D0}\u{5D1}\u{5D2}\u{5D3} \u{5D4}\u{5D5}\u{5D6}";

/// A face named `family` with outlines for `!"#$%&` and the Hebrew letters alef to tav and no Latin letters, as a
/// Hebrew-only face has: it draws neither the sample word nor its own name, and its `cmap` maps punctuation first.
fn hebrew_face(family: &str) -> Vec<u8> {
    use write_fonts::FontBuilder;
    use write_fonts::read::tables::glyf::CurvePoint;
    use write_fonts::tables::cmap::Cmap;
    use write_fonts::tables::glyf::{Contour, GlyfLocaBuilder, Glyph, SimpleGlyph};
    use write_fonts::tables::head::Head;
    use write_fonts::tables::hhea::Hhea;
    use write_fonts::tables::hmtx::{Hmtx, LongMetric};
    use write_fonts::tables::maxp::Maxp;
    use write_fonts::tables::name::{Name, NameRecord};
    use write_fonts::tables::os2::Os2;
    use write_fonts::types::{FWord, GlyphId, NameId};

    let chars: Vec<char> = ('!'..='&').chain('\u{5D0}'..='\u{5EA}').collect();
    let block = || {
        let at = |x, y| CurvePoint { x, y, on_curve: true };
        let mut simple =
            SimpleGlyph { contours: vec![Contour::from(vec![at(50, 0), at(50, 600), at(450, 600), at(450, 0)])], ..SimpleGlyph::default() };
        simple.recompute_bounding_box();
        Glyph::Simple(simple)
    };
    let glyphs: Vec<Glyph> = std::iter::once(Glyph::Empty).chain(chars.iter().map(|_| block())).collect();
    let mut outlines = GlyfLocaBuilder::new();
    for g in &glyphs {
        outlines.add_glyph(g).expect("a valid glyph");
    }
    let (glyf, loca, loca_format) = outlines.build();
    let count = u16::try_from(glyphs.len()).expect("few glyphs");
    let map = chars.iter().zip(1u32..).map(|(&c, g)| (c, GlyphId::new(g)));

    let mut records = vec![
        NameRecord::new(3, 1, 0x409, NameId::new(1), family.to_owned().into()),
        NameRecord::new(3, 1, 0x409, NameId::new(2), "Regular".to_owned().into()),
        NameRecord::new(3, 1, 0x409, NameId::new(4), format!("{family} Regular").into()),
        NameRecord::new(3, 1, 0x409, NameId::new(6), format!("{}-Regular", family.replace(' ', "")).into()),
    ];
    records.sort_by_key(|r| r.name_id);
    let mut builder = FontBuilder::new();
    builder.add_table(&Name::new(records)).expect("name");
    builder.add_table(&Os2 { us_weight_class: 400, us_width_class: 5, ..Default::default() }).expect("OS/2");
    builder.add_table(&Head { units_per_em: 1000, index_to_loc_format: loca_format as i16, ..Default::default() }).expect("head");
    builder
        .add_table(&Hhea { ascender: FWord::new(800), descender: FWord::new(-200), number_of_h_metrics: count, ..Default::default() })
        .expect("hhea");
    builder.add_table(&Hmtx::new(vec![LongMetric::new(600, 50); usize::from(count)], Vec::new())).expect("hmtx");
    builder.add_table(&Maxp::new(count)).expect("maxp");
    builder.add_table(&Cmap::from_mappings(map).expect("a cmap")).expect("cmap");
    builder.add_table(&glyf).expect("glyf");
    builder.add_table(&loca).expect("loca");
    builder.build()
}

/// A face that draws neither the sample word nor its name but draws Hebrew letters samples Hebrew letters in its row,
/// not the punctuation its `cmap` maps first, while a Latin face keeps the sample word.
#[trial]
fn a_hebrew_face_without_latin_letters_samples_hebrew_letters() {
    let hebrew = hebrew_face("Test Hebrew");
    let catalog = catalog_of(&[INTER_REGULAR, &hebrew]);
    let mut family = "Inter".to_owned();
    let mut settings = FontPickerSettings::default();
    let mut fx = Fixture::new(move |ui| {
        FontPicker::new("Font family", Bind::bound(&mut family), &catalog).settings(Bind::bound(&mut settings)).show(ui);
    });
    fx.in_room(Room::Window);
    fx.settle();
    open(&mut fx);
    assert!(fx.by_label("Inter: Sample").is_some(), "a face that draws the sample word shows it");
    assert!(fx.by_label("Test Hebrew: !\"#$%&").is_none(), "the Hebrew face's sample is not its first mapped punctuation");
    assert!(fx.by_label(&format!("Test Hebrew: {HEBREW_TEXT}")).is_some(), "the Hebrew face samples Hebrew letters");
}

/// The sample texts the host offers in the chips rigs: the selection's text first, then a fixed word.
const SAMPLE_TEXTS: [(&str, &str, &str); 2] = [("selection", "Selected Text", "Hello"), ("word", "Word", "Abc")];

/// An open library list in the `Chips` layout over Inter, keeping `settings`, with the host's sample texts when
/// `offered` and "Hello" as the preview text.
fn sample_texts_rig(settings: Rc<RefCell<FontPickerSettings>>, offered: bool) -> Fixture {
    sample_texts_rig_with(settings, offered, Some(FontFilters::default()))
}

/// [`sample_texts_rig`] with the filters bound only when `filters` is given.
fn sample_texts_rig_with(settings: Rc<RefCell<FontPickerSettings>>, offered: bool, filters: Option<FontFilters>) -> Fixture {
    let mut fx = closed_sample_texts_rig(settings, offered, filters);
    open(&mut fx);
    fx
}

/// [`sample_texts_rig_with`] before the list opens, with nothing focused.
fn closed_sample_texts_rig(settings: Rc<RefCell<FontPickerSettings>>, offered: bool, filters: Option<FontFilters>) -> Fixture {
    let catalog = catalog_of(&[INTER_REGULAR]);
    let mut family = "Inter".to_owned();
    let mut filters = filters;
    let mut fx = Fixture::new(move |ui| {
        let texts: Vec<SampleText<'_>> =
            if offered { SAMPLE_TEXTS.iter().map(|(key, label, text)| SampleText::new(key, *label, text)).collect() } else { Vec::new() };
        let mut settings = settings.borrow_mut();
        let mut picker = FontPicker::new("Font family", Bind::bound(&mut family), &catalog)
            .settings(Bind::bound(&mut settings))
            .filter_layout(FilterLayout::Chips)
            .preview_text("Hello")
            .sample_texts(&texts);
        if let Some(filters) = filters.as_mut() {
            picker = picker.filters(Bind::bound(filters));
        }
        picker.show(ui);
    });
    fx.in_room(Room::Window);
    fx.settle();
    fx
}

/// The host's sample texts make a Sample Text dropdown beside the preview size: the rows and the banner show the
/// chosen text (the first while none is chosen), a choice from the dropdown is kept in the settings and every row
/// follows it, and a stored choice the host no longer offers falls back to the first. Without sample texts there is
/// no dropdown, and the preview text shows in the banner only.
#[trial]
fn the_sample_text_dropdown_picks_what_every_sample_shows() {
    let settings = Rc::new(RefCell::new(FontPickerSettings::default()));
    let mut fx = sample_texts_rig(Rc::clone(&settings), true);
    assert!(fx.by_label("Inter: Hello").is_some(), "with no choice stored the rows show the first sample text");
    let dropdown = fx.by_label("Sample Text").expect("the sample text dropdown");
    fx.click(&dropdown);
    fx.settle();
    let word = fx.by_label("Word").expect("the dropdown lists the host's sample texts");
    fx.click(&word);
    fx.settle();
    assert_eq!(settings.borrow().sample_text.as_deref(), Some("word"), "the choice is kept in the settings");
    assert!(fx.by_label("Inter: Abc").is_some(), "the row follows the chosen sample text");
    assert!(fx.by_label("Inter: Hello").is_none(), "no row keeps the earlier text");
    let banner = fx.by_label("Font preview: Inter").expect("the banner names the current family").rect;
    let in_banner = |text: &str| fx.texts().iter().any(|painted| painted.text == text && banner.contains(painted.rect.center()));
    assert!(in_banner("Abc"), "the banner shows the chosen text");
    assert!(!in_banner("Hello"), "the banner no longer shows the earlier text");

    let stored = |key: &str| {
        let mut settings = FontPickerSettings::default();
        settings.sample_text = Some(key.to_owned());
        Rc::new(RefCell::new(settings))
    };
    let fx = sample_texts_rig(stored("gone"), true);
    assert!(fx.by_label("Inter: Hello").is_some(), "a choice the host no longer offers falls back to the first sample text");

    let fx = sample_texts_rig(stored("word"), false);
    assert!(fx.by_label("Sample Text").is_none(), "without the host's sample texts there is no dropdown");
    assert!(fx.by_label("Inter: Sample").is_some(), "without sample texts the rows show the sample word");
}

/// A library list in the `Chips` layout without bound filters still offers the Sample Text dropdown, and a choice
/// from it changes every row.
#[trial]
fn the_sample_text_dropdown_shows_without_bound_filters() {
    let settings = Rc::new(RefCell::new(FontPickerSettings::default()));
    let mut fx = sample_texts_rig_with(Rc::clone(&settings), true, None);
    assert!(fx.by_label("Inter: Hello").is_some(), "the rows show the first sample text");
    let dropdown = fx.by_label("Sample Text").expect("the sample text dropdown without bound filters");
    fx.click(&dropdown);
    fx.settle();
    let word = fx.by_label("Word").expect("the dropdown lists the host's sample texts");
    fx.click(&word);
    fx.settle();
    assert_eq!(settings.borrow().sample_text.as_deref(), Some("word"), "the choice is kept in the settings");
    assert!(fx.by_label("Inter: Abc").is_some(), "the row follows the chosen sample text");
}

#[trial]
fn explicitly_picking_the_fallback_sample_replaces_an_unavailable_key() {
    let mut initial = FontPickerSettings::default();
    initial.sample_text = Some("gone".to_owned());
    let settings = Rc::new(RefCell::new(initial));
    let mut fx = sample_texts_rig(Rc::clone(&settings), true);
    assert!(fx.by_label("Inter: Hello").is_some(), "the first offered sample is shown");
    assert_eq!(settings.borrow().sample_text.as_deref(), Some("gone"), "opening preserves the unavailable choice");

    let dropdown = fx.by_label("Sample Text").expect("sample text dropdown");
    fx.click(&dropdown).settle();
    assert_eq!(settings.borrow().sample_text.as_deref(), Some("gone"), "opening the dropdown still preserves the choice");
    let fallback = fx.by_label("Selected Text").expect("first offered sample");
    fx.click(&fallback).settle();
    assert_eq!(settings.borrow().sample_text.as_deref(), Some("selection"), "an explicit pick replaces the unavailable key");
    assert!(fx.by_label("Inter: Hello").is_some(), "the preview remains the chosen sample");
}

/// The repository's Noto Sans CJK SC subset (CFF): its line (hhea 1160/-288) is taller than Inter's.
const CJK_SUBSET: &[u8] = include_bytes!("../../../ui-contract/tests/fonts/NotoSansCJKsc-test.otf");

/// "中文", which the subset draws and Inter lacks.
const CJK_TEXT: &str = "\u{4E2D}\u{6587}";

/// An open library list at Large over Inter and the CJK subset, with `family` current and the sample text `text`
/// holds at each pass.
fn cjk_rig(family: &'static str, text: Rc<Cell<Option<&'static str>>>) -> Fixture {
    let catalog = catalog_of(&[INTER_REGULAR, CJK_SUBSET]);
    let mut family = family.to_owned();
    let mut settings = FontPickerSettings::default();
    settings.preview = FontPreviewSize::Large;
    let mut fx = Fixture::new(move |ui| {
        let texts = text.get().map(|text| [SampleText::new("text", "Text", text)]);
        let mut picker = FontPicker::new("Font family", Bind::bound(&mut family), &catalog).settings(Bind::bound(&mut settings));
        if let Some(texts) = &texts {
            picker = picker.sample_texts(texts);
        }
        picker.show(ui);
    });
    fx.in_room(Room::Window);
    fx.settle();
    open(&mut fx);
    fx
}

/// The host's sample text can arrive while the list is open (a selection made after the menu opened): every row follows it,
/// in a CJK face too, and no row keeps the sample word.
#[trial]
fn rows_show_the_sample_text_that_arrives_after_the_list_opened() {
    let text = Rc::new(Cell::new(None));
    let mut fx = cjk_rig("Inter", Rc::clone(&text));
    assert!(fx.by_label("Inter: Sample").is_some(), "without a sample text the rows show the sample word");
    text.set(Some(CJK_TEXT));
    fx.settle();
    assert!(fx.by_label(&format!("Noto Sans CJK SC: {CJK_TEXT}")).is_some(), "the CJK face's row shows the sample text");
    assert!(fx.by_label("Inter: Inter").is_some(), "Inter lacks the text's letters: its row shows its name");
    for family in ["Inter", "Noto Sans CJK SC"] {
        assert!(fx.by_label(&format!("{family}: Sample")).is_none(), "{family}'s row no longer shows the sample word");
    }
}

/// The baseline of a painted text, on screen.
fn baseline_of(text: &egui::epaint::TextShape) -> f32 {
    let row = text.galley.rows.first().expect("a row");
    text.pos.y + row.pos.y + row.row.glyphs.first().map_or(row.row.size.y, |glyph| glyph.pos.y)
}

/// Faces whose lines differ (Inter's and the CJK subset's, which is taller) sit on one baseline in their rows, and each
/// sample's ink, the rows' and the banner's, stays inside its band: none is clipped.
#[trial]
fn every_sample_sits_on_one_baseline_inside_its_band() {
    let mut fx = cjk_rig("Noto Sans CJK SC", Rc::new(Cell::new(Some(CJK_TEXT))));
    let shapes = fx.frame_clipped_shapes();
    let painted = |text: &str, band: egui::Rect| {
        shapes
            .iter()
            .filter_map(|(_, shape)| match shape {
                egui::Shape::Text(painted) if painted.galley.job.text == text => Some(painted),
                _ => None,
            })
            .find(|painted| band.contains(painted.visual_bounding_rect().center()))
            .unwrap_or_else(|| panic!("{text} painted in {band:?}"))
    };
    let mut offsets = Vec::new();
    for (family, text) in [("Inter", "Inter"), ("Noto Sans CJK SC", CJK_TEXT)] {
        let band = fx.by_label(&format!("{family}: {text}")).unwrap_or_else(|| panic!("{family}'s sample")).rect;
        let sample = painted(text, band);
        let ink = sample.visual_bounding_rect();
        assert!(band.expand(0.01).contains_rect(ink), "{family}'s ink {ink:?} stays inside its band {band:?}");
        offsets.push(baseline_of(sample) - band.top());
    }
    assert!((offsets[0] - offsets[1]).abs() < 0.5, "both samples sit on one baseline in their bands: {offsets:?}");
    let banner = fx.by_label("Font preview: Noto Sans CJK SC").expect("the banner").rect;
    let ink = painted(CJK_TEXT, banner).visual_bounding_rect();
    assert!(banner.contains_rect(ink), "the banner's ink {ink:?} stays inside the banner {banner:?}");
    let name = fx.texts().iter().find(|text| text.text == "Noto Sans CJK SC" && banner.contains_rect(text.rect)).expect("the banner's name").rect;
    assert!(ink.top() >= name.bottom(), "the banner's sample stays below its name: {ink:?} {name:?}");
}

/// Production's and Photoshop's row: the star first, then the names in one column whether or not a family has styles
/// to open (a recent row included), the sample after the name; and a rule, not blank room, ends the recent group.
#[trial]
fn family_names_line_up_after_the_star_and_before_the_sample() {
    let (fx, _) = library_rig(Vec::new());
    let banner = fx.by_label("Font preview: Inter").expect("the banner names the current family").rect;
    let names: Vec<egui::Rect> = fx
        .texts()
        .iter()
        .filter(|painted| (painted.text == "Inter" || painted.text == "Hack") && painted.rect.top() >= banner.bottom())
        .map(|painted| painted.rect)
        .collect();
    assert_eq!(names.len(), 3, "Hack in the recent group and in the list, Inter once: {names:?}");
    assert!(names.iter().all(|rect| (rect.left() - names[0].left()).abs() < 0.5), "the names start at one x: {names:?}");
    let star = fx.by_label("Favorite Inter").expect("Inter's star").rect;
    let inter = names.iter().find(|rect| (rect.center().y - star.center().y).abs() < star.height()).expect("Inter's name beside its star");
    assert!(star.right() <= inter.left(), "the star comes first: {star:?} {inter:?}");
    let sample =
        fx.texts().iter().all(|painted| painted.text != "Sample" || painted.rect.top() < banner.bottom() || painted.rect.left() >= inter.right());
    assert!(sample, "no sample before a name");
    // The recent group's row is the top one; the rule lies between it and the next name, lower than the room between.
    let recent = names.iter().map(|rect| rect.bottom()).fold(f32::INFINITY, f32::min);
    let next = names.iter().map(|rect| rect.top()).filter(|top| *top > recent).fold(f32::INFINITY, f32::min);
    let rule = fx
        .shape_bounds()
        .iter()
        .any(|shape| shape.top() >= recent && shape.bottom() <= next && shape.height() < (next - recent) && shape.width() > star.width() * 4.0);
    assert!(rule, "a rule under the recent group");
}

/// A click on a row's star stars the family without picking it or closing the list.
#[trial]
fn a_star_flips_the_favourite_without_picking_or_closing() {
    let (mut fx, state) = library_rig(Vec::new());
    let star = fx.by_label("Favorite Hack").expect("Hack's star");
    fx.click(&star);
    fx.settle();
    assert!(fx.by_label("Favorite Inter").is_some(), "the list stays open");
    let state = state.borrow();
    assert_eq!(state.settings.favorites, ["Hack"], "Hack is starred");
    assert_eq!(state.family, "Inter", "the star picks nothing");
}

#[trial]
fn secondary_click_on_a_library_family_records_the_pick_but_its_star_does_not() {
    let (mut fx, state) = library_rig(Vec::new());
    fx.key(Key::F10, Modifiers::SHIFT);
    fx.settle();
    assert!(present(&fx, "Favorite Inter"), "the keyboard context request leaves the list open");
    assert_eq!(state.borrow().family, "Inter");

    let star = fx.by_label("Favorite Hack").expect("Hack's star").rect.center();
    secondary_click(&mut fx, star);
    assert!(present(&fx, "Favorite Inter"), "the star leaves the list open");
    assert_eq!(state.borrow().family, "Inter");
    assert!(state.borrow().settings.favorites.is_empty());

    let row = fx.by_label("Hack").expect("the accessible Hack option").rect;
    let family =
        fx.texts().iter().find(|text| text.text == "Hack" && row.contains(text.rect.center())).expect("the name inside the Hack row").rect.center();
    secondary_click(&mut fx, family);
    assert_eq!(state.borrow().family, "Hack");
    assert_eq!(state.borrow().settings.recent, ["Hack"]);
    assert!(!present(&fx, "Favorite Inter"), "the pick closes the list");

    let field = fx.by_label("Font family").expect("the family field");
    fx.click(&field);
    fx.settle();
    let banner = fx.by_label("Font preview: Hack").expect("the banner for the selected font").rect;
    let inter = fx.texts().iter().find(|text| text.text == "Inter" && text.rect.top() >= banner.bottom()).expect("an Inter row").rect.center();
    secondary_click(&mut fx, inter);
    assert_eq!(state.borrow().family, "Inter");
    assert_eq!(state.borrow().settings.recent, ["Inter", "Hack"], "secondary picks share the newest-first list");
}

#[trial]
fn secondary_click_on_a_library_style_commits_the_family_and_style_once() {
    let catalog = catalog_of(&[INTER_REGULAR, INTER_SEMIBOLD]);
    let (mut fx, seen) = rig(catalog, Vec::new());
    open(&mut fx);
    let inter = fx.by_label("Inter").expect("the family row");
    fx.access(AccessActionKind::Expand, &inter);
    fx.settle();
    let style = fx.texts().iter().find(|text| text.text == "SemiBold").expect("the expanded style").rect.center();
    secondary_click(&mut fx, style);
    assert_eq!(seen.borrow().picks, [("Inter".to_owned(), Some("SemiBold".to_owned()))]);
    assert!(!present(&fx, "SemiBold"), "the style pick closes the list");
}

fn clipped_names_below_banner(fx: &mut Fixture, banner_bottom: f32) -> Vec<(String, egui::Rect)> {
    fx.frame_clipped_shapes()
        .into_iter()
        .filter_map(|(clip, shape)| {
            let egui::Shape::Text(text) = shape else { return None };
            let ink = text.visual_bounding_rect();
            let center = ink.center();
            (center.y >= banner_bottom && clip.contains(center)).then(|| (text.galley.job.text.clone(), ink))
        })
        .collect()
}

fn assert_library_reopens_at_recents(with_host_row: bool) {
    let served = (0..60).map(|i| format!("Zulu Fixture {i:02}")).collect();
    let host = if with_host_row { vec![HostFontRow::action("load", "Load document font")] } else { Vec::new() };
    let (mut fx, state) = library_rig_with_host(served, host);
    let banner = fx.by_label("Font preview: Inter").expect("the preview above the rows").rect;
    let rows = clipped_names_below_banner(&mut fx, banner.bottom());
    assert!(rows.iter().any(|(name, _)| name == "Hack"), "the recent row starts in view below the banner");
    let recent = rows.iter().find(|(name, _)| name == "Hack").expect("the visible recent row").1;
    // The optional host action and recent section can put the first regular family below this fixture's viewport.
    // Scroll from a row the picker actually paints instead of assuming Inter is initially visible.
    fx.frame(vec![moved(recent.center())]);
    for _ in 0..5 {
        fx.frame(vec![wheel_lines(-6.0)]);
    }
    fx.settle();
    let rows = clipped_names_below_banner(&mut fx, banner.bottom());
    assert!(rows.iter().all(|(name, _)| name != "Hack" && name != "Inter"), "the open list stays scrolled past its top rows: {rows:?}");
    assert!(rows.iter().any(|(name, _)| name.starts_with("Zulu Fixture ")), "the list shows later families after scrolling");

    fx.key(Key::Escape, Modifiers::NONE);
    fx.settle();
    let field = fx.by_label("Font family").expect("the family field");
    fx.click(&field);
    fx.settle();
    let banner = fx.by_label("Font preview: Inter").expect("the reopened preview").rect;
    let rows = clipped_names_below_banner(&mut fx, banner.bottom());
    let hack =
        rows.iter().filter(|(name, _)| name == "Hack").map(|(_, rect)| rect.top()).min_by(f32::total_cmp).expect("the recent font paints again");
    if with_host_row {
        let host = rows.iter().find(|(name, _)| name == "Load document font").expect("the host row still paints").1;
        assert!(host.top() < hack, "the host row still precedes the recent group");
    }

    // The host row can put the selected regular family below the reset view. Its selected row stays in the list's
    // accessibility tree, so ScrollIntoView reaches it without changing the lead or keyboard choice.
    if with_host_row {
        let inter = fx.by_label("Inter").expect("the selected regular family remains accessible below the reset view");
        fx.access(AccessActionKind::ScrollIntoView, &inter).settle();
        assert_eq!(state.borrow().family, "Inter", "scrolling the current row into view does not change the keyboard choice");
    }
    let rows = clipped_names_below_banner(&mut fx, banner.bottom());
    let hack = rows.iter().find(|(name, _)| name == "Hack").expect("the recent font paints again").1;
    let inter = rows.iter().find(|(name, _)| name == "Inter").expect("the current font paints in the regular list").1;
    assert!(hack.top() < inter.top(), "the recent group is above the regular list");
    fx.key(Key::Enter, Modifiers::NONE);
    fx.settle();
    assert_eq!(state.borrow().family, "Inter", "scrolling to the recent group does not make it the keyboard choice");
    assert_eq!(state.borrow().settings.recent, ["Inter", "Hack"], "Enter picked the current family");
}

/// A keyboard lead in a fitted resizable popup belongs to the visible, scrollable list.
#[trial]
fn keyboard_preview_stays_visible_in_the_fitted_font_picker() {
    use craft_ui::contract::SaveKey;

    for kind in [FontPickerKind::Library, FontPickerKind::Plain] {
        for resizable in [false, true] {
            let catalog = catalog_of(&[INTER_REGULAR]);
            // Use names short enough to paint in the narrow Library row even beside its availability badge.
            let served: Vec<_> = (0..30).map(|i| format!("Zulu {i:02}")).collect();
            let mut settings = FontPickerSettings::default();
            let mut filters = FontFilters::default();
            let selected = Rc::new(RefCell::new(Seen { family: "Inter".to_owned(), ..Seen::default() }));
            let shown = Rc::clone(&selected);
            let mut fx = Fixture::new(move |ui| {
                ui.add_space(250.0);
                let mut seen = shown.borrow_mut();
                let mut picker = FontPicker::new("Font family", Bind::bound(&mut seen.family), &catalog)
                    .kind(kind)
                    .settings(Bind::bound(&mut settings))
                    .filters(Bind::bound(&mut filters))
                    .served(&served);
                if resizable {
                    picker = picker.remember_popup_size(SaveKey::new("craft_font_manager_tests.font_picker_keyboard_viewport"));
                }
                let out = picker.show(ui);
                match out.preview {
                    Preview::Shows(family) => seen.preview = Some(family),
                    Preview::Ended => seen.preview = None,
                    _ => {}
                }
            });
            fx.in_room(Room::Window);
            fx.window(egui::vec2(780.0, 620.0)).settle();
            open(&mut fx);
            for _ in 0..12 {
                fx.key(Key::ArrowDown, Modifiers::NONE).settle();
            }
            let active = selected.borrow().preview.clone().expect("the keyboard previews a family beyond the first rows");
            assert!(active.starts_with("Zulu "), "the keyboard reached the served rows: {active}");
            // Read both the painted shapes and accessibility bounds from the same frame.
            let shapes = fx.frame_clipped_shapes();
            let row = fx.by_label(&active).expect("the active row is accessible").rect;
            assert!(row.height() > 0.0, "the active row is visible in the list: {kind:?}, resizable={resizable}, {active}, {row:?}");
            // A row's text is painted with the row's visible part as its clip, so that clip holds the whole row only when no edge is cut off.
            assert!(
                shapes.iter().any(|(clip, shape)| {
                    let egui::Shape::Text(text) = shape else { return false };
                    let ink = text.visual_bounding_rect();
                    text.galley.job.text == active && row.expand(0.01).contains_rect(ink) && clip.expand(0.01).contains_rect(row)
                }),
                "the whole active row and its text are painted inside the viewport: {kind:?}, resizable={resizable}, {active}, {row:?}, {:?}",
                shapes
                    .iter()
                    .filter_map(|(clip, shape)| match shape {
                        egui::Shape::Text(text) => Some((text.galley.job.text.as_str(), text.visual_bounding_rect(), clip)),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            );
        }
    }
}

#[trial]
fn reopening_a_scrolled_font_library_shows_recents_and_keeps_the_current_keyboard_choice() {
    assert_library_reopens_at_recents(false);
}

#[trial]
fn reopening_a_scrolled_font_library_shows_recents_below_host_rows() {
    assert_library_reopens_at_recents(true);
}

/// The class column is a list of options: a class narrows the list, All Classes brings every family back.
#[trial]
fn a_class_narrows_the_list_and_all_classes_restores_it() {
    let (mut fx, _) = library_rig(Vec::new());
    let monospace = fx.by_label("Monospace").expect("the Monospace class");
    fx.click(&monospace);
    fx.settle();
    assert!(fx.by_label("Favorite Hack").is_some(), "Hack is monospaced");
    assert!(fx.by_label("Favorite Inter").is_none(), "Inter is not");
    let all = fx.by_label("All Classes").expect("All Classes");
    fx.click(&all);
    fx.settle();
    assert!(fx.by_label("Favorite Inter").is_some(), "every family is back");
}

#[trial]
fn a_click_on_a_rows_sample_picks_its_family() {
    let (mut fx, seen) = rig(catalog_of(&[INTER_REGULAR]), vec![]);
    open(&mut fx);
    let inter = fx.by_label("Inter").expect("the Inter row");
    let sample = fx
        .texts()
        .iter()
        .find(|painted| painted.text == "Sample" && inter.rect.contains(painted.rect.center()))
        .map(|painted| painted.rect.center())
        .expect("Inter's row shows its sample");
    fx.click_at(sample);
    fx.settle();
    assert_eq!(seen.borrow().picks, [("Inter".to_owned(), Some("Regular".to_owned()))], "the click picks the row and its only style");
}

/// The open list loads its rows' faces through the host's jobs, never in a pass, and a list opened again over the
/// same rows loads none of them again.
#[trial]
fn the_list_loads_its_sample_faces_off_the_pass_and_once() {
    let jobs = Arc::new(craft_host::ManualJobs::new());
    let host = craft_host::Host::builder(craft_host::AppInfo { id: "trial", name: "Trial", version: "0" }).jobs(jobs.clone()).build();
    let (mut fx, _) = rig(catalog_of(&[INTER_REGULAR, epaint_default_fonts::HACK_REGULAR]), vec![]);
    fx.host(Arc::new(host));
    open(&mut fx);
    assert!(present(&fx, "Inter"), "the rows show while their faces load");
    assert!(jobs.waiting() > 0, "the rows' faces wait for the host's jobs");
    jobs.run_all();
    fx.settle();
    fx.key(Key::Escape, Modifiers::NONE);
    fx.settle();
    open(&mut fx);
    fx.frame(vec![]);
    assert_eq!(jobs.waiting(), 0, "the list opened again loads no face");
}

#[trial]
fn the_closed_field_skips_building_stops_while_idle_and_steps_on_input() {
    let all = listed(&three_faces(), &FontFilters::default(), &[]);
    assert_eq!(all.len(), 3);

    let (mut fx, seen) = rig(three_faces(), vec![]);
    seen.borrow_mut().family = all[0].clone();
    fx.frame(vec![]);
    let before = craft_font_manager::picker::stop_builds(fx.ctx());
    for _ in 0..5 {
        fx.frame(vec![]);
    }
    assert_eq!(craft_font_manager::picker::stop_builds(fx.ctx()), before, "idle closed frames do not rebuild stops");

    aim_at_field(&mut fx);
    assert_eq!(craft_font_manager::picker::stop_builds(fx.ctx()), before, "focusing and hovering without stepping do not rebuild stops");

    fx.key(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(seen.borrow().family, all[1], "ArrowDown steps to the next family");
    let after_key = craft_font_manager::picker::stop_builds(fx.ctx());
    assert_eq!(after_key, before + 1, "one ArrowDown builds stops once");

    fx.frame(vec![wheel_lines(-1.0)]);
    assert_eq!(seen.borrow().family, all[2], "wheel down steps to the following family");
    let after_wheel = craft_font_manager::picker::stop_builds(fx.ctx());
    assert_eq!(after_wheel, after_key + 1, "one wheel tick builds stops once");

    fx.advance(GESTURE_GAP * 2.0).idle(3);
    assert_eq!(seen.borrow().picks.last().map(|(f, _)| f.as_str()), Some(all[2].as_str()), "wheel end commits the stepped family");
    assert_eq!(craft_font_manager::picker::stop_builds(fx.ctx()), after_wheel, "wheel end and idle frames do not rebuild stops");
}

#[trial]
fn east_asian_script_filter_keeps_cjk_faces_and_narrows_a_plain_picker() {
    const THAI: &[u8] = include_bytes!("../../../font-subset/tests/data/sarabun/Sarabun-Regular.ttf");
    const CJK: &[u8] = include_bytes!("../../../ui-contract/tests/fonts/NotoSansCJKsc-test.otf");
    let catalog = catalog_of(&[INTER_REGULAR, THAI, CJK]);
    let mut filters = FontFilters::default();
    filters.script = Some(FontScript::EastAsian);

    let filtered = listed(&catalog, &filters, &[]);
    assert!(filtered.iter().any(|family| family.contains("CJK")), "expected East Asian family in {filtered:?}");
    assert!(!filtered.iter().any(|family| family.contains("Inter") || family.contains("Sarabun")), "unexpected non-CJK family in {filtered:?}");

    let mut family = String::new();
    let mut fx = Fixture::new(move |ui| {
        let _ = FontPicker::new("Asian text font", Bind::bound(&mut family), &catalog)
            .kind(FontPickerKind::Plain)
            .filters(Bind::given(filters.clone()))
            .show(ui);
    });
    // The script reads run as host jobs; the trial runs them itself before reading the rows.
    let jobs = Arc::new(craft_host::ManualJobs::new());
    let host = craft_host::Host::builder(craft_host::AppInfo { id: "trial", name: "Trial", version: "0" }).jobs(jobs.clone()).build();
    fx.host(Arc::new(host));
    fx.in_room(Room::Window);
    fx.settle();
    open(&mut fx);
    while jobs.run_all() > 0 {
        fx.settle();
    }

    let words = FontPickerWords::default();
    assert!(!present(&fx, words.clear.as_str()), "plain picker keeps the filter bar hidden");
    assert!(present(&fx, "Noto Sans CJK SC"), "plain picker with East Asian filter lists CJK font");
    assert!(!present(&fx, "Inter"), "plain picker with East Asian filter excludes Latin font");
    assert!(!present(&fx, "Sarabun"), "plain picker with East Asian filter excludes Thai font");
}

/// In the `Toolbar` layout the host's scripts make a Script select in the filter row: a pick from it narrows the
/// list to the faces of that script, as the script chips do in the `Chips` layout.
#[trial]
fn the_toolbar_script_select_filters_by_script() {
    let deva = face_mapping("Test Devanagari", &['\u{0915}', '\u{093E}']);
    let catalog = catalog_of(&[INTER_REGULAR, &deva]);
    let picked = Rc::new(RefCell::new(FontFilters::default()));
    let kept = Rc::clone(&picked);
    let mut family = "Inter".to_owned();
    let mut fx = Fixture::new(move |ui| {
        let mut filters = kept.borrow_mut();
        FontPicker::new("Font family", Bind::bound(&mut family), &catalog)
            .filters(Bind::bound(&mut filters))
            .scripts(&[FontScript::Latin, FontScript::Devanagari])
            .show(ui);
    });
    // The script reads run as host jobs; the trial runs them itself, so the list is read when it is checked.
    let jobs = Arc::new(craft_host::ManualJobs::new());
    let host = craft_host::Host::builder(craft_host::AppInfo { id: "trial", name: "Trial", version: "0" }).jobs(jobs.clone()).build();
    fx.host(Arc::new(host));
    fx.in_room(Room::Window);
    fx.settle();
    open(&mut fx);
    let inters = |fx: &Fixture| fx.texts().iter().filter(|painted| painted.text.contains("Inter")).count();
    let before = inters(&fx);
    let select = fx.by_label("Script").expect("the Script select in the toolbar row");
    fx.click(&select);
    fx.settle();
    let devanagari = fx.by_label("Devanagari").expect("the select lists the host's scripts");
    fx.click(&devanagari);
    fx.settle();
    assert_eq!(picked.borrow().script, Some(FontScript::Devanagari), "the pick is the filters' script");
    while jobs.run_all() > 0 {
        fx.settle();
    }
    assert!(present(&fx, "Test Devanagari"), "the Devanagari family is listed once the reads finished");
    assert!(inters(&fx) < before, "a Latin-only family leaves the list ({} of {before} left)", inters(&fx));
}

/// A kept script the host no longer offers still narrows the list, so the closed Script select names it rather than
/// showing a blank face.
#[trial]
fn the_toolbar_script_select_names_a_kept_script_the_host_does_not_offer() {
    let catalog = catalog_of(&[INTER_REGULAR]);
    let mut family = "Inter".to_owned();
    let mut filters = FontFilters::default();
    filters.script = Some(FontScript::Thai);
    let mut fx = Fixture::new(move |ui| {
        FontPicker::new("Font family", Bind::bound(&mut family), &catalog)
            .filters(Bind::bound(&mut filters))
            .scripts(&[FontScript::Latin, FontScript::Devanagari])
            .show(ui);
    });
    fx.in_room(Room::Window);
    fx.settle();
    open(&mut fx);
    assert!(present(&fx, "Thai"), "the closed select names the kept script");
}

/// The `Toolbar` filter row's Clear (storytold/photocraft#10084): it reads "Clear", stands as tall as the filter
/// toggles beside it and is the standard push button that asks for no variant, not the flat ghost, under the outline and
/// the filled push looks; a click on it turns every filter off.
#[trial]
fn the_toolbar_clear_button_is_the_standard_push_button_as_tall_as_the_toggles() {
    let words = FontPickerWords::default();
    for look in [PushButtonLook::Outline, PushButtonLook::Filled] {
        let catalog = catalog_of(&[INTER_REGULAR]);
        let mut favorites = FontFilters::default();
        favorites.favorites = true;
        let filters = Rc::new(RefCell::new(favorites));
        let kept = Rc::clone(&filters);
        let mut family = "Inter".to_owned();
        let mut fx = Fixture::new(move |ui| {
            let mut filters = kept.borrow_mut();
            FontPicker::new("Font family", Bind::bound(&mut family), &catalog).filters(Bind::bound(&mut filters)).show(ui);
            // A plain standard push button: it asks for no variant.
            let _ = Button::new("Cancel").show(ui);
        });
        fx.root_value(look);
        fx.in_room(Room::Window);
        fx.settle();
        open(&mut fx);
        assert!(fx.by_label("Clear All").is_none(), "{look:?}: the button reads Clear, not Clear All");
        let clear = fx.by_label(words.clear.as_str()).expect("the filter row shows Clear");
        let toggle = fx.by_label(words.variable_tip.as_str()).expect("the filter row shows the variable fonts toggle");
        assert!(
            (clear.rect.height() - toggle.rect.height()).abs() < 0.5,
            "{look:?}: Clear is as tall as the toggles beside it: {} against {}",
            clear.rect.height(),
            toggle.rect.height()
        );
        let seen: Vec<Variant> = fx.styles_of(std::any::type_name::<Button<'static>>()).iter().map(|style| style.variant).collect();
        assert!(!seen.is_empty(), "{look:?}: the push buttons' styles are recorded");
        assert!(!seen.contains(&Variant::GHOST), "{look:?}: Clear is not the flat ghost button: {seen:?}");
        assert!(
            seen.windows(2).all(|pair| pair[0] == pair[1]),
            "{look:?}: Clear takes the look of the standard push button that asks for no variant: {seen:?}"
        );
        fx.click(&clear).settle();
        assert!(!filters.borrow().any(), "{look:?}: Clear turns every filter off");
    }
}

/// A catalog whose first scan stops until the trial lets it finish. Its waits end with the scan, also when it fails.
struct HeldScan {
    catalog: Arc<Catalog>,
    /// Gets `true` when the scan has started and `false` when it failed.
    started: Receiver<bool>,
    release: Sender<()>,
    /// Disconnected when the scan's thread ends.
    ended: Receiver<()>,
}

std::thread_local! {
    /// The sending side of [`HeldScan::ended`], which a scan's thread drops when it ends.
    static SCAN_THREAD: Cell<Option<Sender<()>>> = const { Cell::new(None) };
}

impl HeldScan {
    fn new() -> HeldScan {
        let (entered, started) = channel();
        let failed = entered.clone();
        let (release, released) = channel();
        let released = Mutex::new(released);
        let (running, ended) = channel();
        let running = Mutex::new(Some(running));
        let catalog = Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false).with_lister(Arc::new(move || {
            SCAN_THREAD.set(running.lock().unwrap_or_else(PoisonError::into_inner).take());
            let _ = entered.send(true);
            // An error means that the trial has let the scan finish, or has failed.
            let _ = released.lock().unwrap_or_else(PoisonError::into_inner).recv();
            Vec::new()
        }));
        catalog.notify_scan_failure(move || _ = failed.send(false));
        HeldScan { catalog: Arc::new(catalog), started, release, ended }
    }

    /// Waits until the scan that a picker started is held, and fails when no picker started one.
    fn wait_started(&self) {
        // The thread of a running scan holds the catalog, and only a catalog without a scan starts one here.
        let holders = Arc::strong_count(&self.catalog);
        self.catalog.scan_in_background();
        assert_eq!(Arc::strong_count(&self.catalog), holders, "the picker started the scan");
        assert_eq!(self.started.recv(), Ok(true), "the scan started");
    }

    /// Lets the scan finish, and waits for the end of its thread, which has called everything that waited for the scan.
    fn finish(self) {
        drop(self.release);
        assert!(self.ended.recv().is_err(), "nothing is sent");
    }
}

#[trial]
fn unloaded_picker_does_not_schedule_polling_repaints() {
    let scan = HeldScan::new();
    let catalog = Arc::clone(&scan.catalog);
    let (mut fx, _seen) = rig(Arc::clone(&catalog), vec![]);
    fx.frame(vec![]);
    scan.wait_started();
    fx.frame(vec![]);
    assert!(fx.repaint_delay().is_none(), "waiting font picker must rely on notify_when_ready instead of polling request_repaint_after");
    scan.finish();
    assert!(catalog.is_ready());
}

#[trial]
fn memoized_picker_updates_when_catalog_scan_finishes() {
    use craft_ui::contract::{MemoProps, MemoView, Tracked};

    #[derive(MemoProps)]
    struct MemoPicker<'a> {
        family: &'a Tracked<String>,
        #[memo_props(covered_by = "catalog_id", reason = "test keeps one catalog")]
        catalog: &'a Arc<Catalog>,
        catalog_id: u64,
    }

    fn show_picker(props: &mut MemoPicker<'_>, ui: &mut egui::Ui) {
        let mut family = props.family.as_str().to_owned();
        let _ = FontPicker::new("Font family", Bind::bound(&mut family), props.catalog).show(ui);
    }

    let scan = HeldScan::new();
    let catalog = Arc::clone(&scan.catalog);
    catalog.add_bytes(INTER_REGULAR.to_vec(), Source::Bundled, &Limits::default()).expect("a font file");
    let catalog_id = catalog.id();
    let ready_cat = Arc::clone(&catalog);
    let family = Tracked::new(String::from("Inter"));
    let loading = FontPickerWords::default().loading.as_str().to_owned();
    let mut fx = Fixture::new(move |ui| {
        let props = MemoPicker { family: &family, catalog: &catalog, catalog_id };
        let _ = MemoView::new("memo_picker", props, show_picker).show(ui);
    });
    fx.in_room(Room::Window);
    fx.settle();
    scan.wait_started();
    fx.frame(vec![]);
    assert!(present(&fx, &loading), "memoized picker shows Loading while catalog scans");
    assert!(fx.repaint_delay().is_none(), "memoized picker schedules no polling repaints");

    // The picker asked for its wakeup in the frames above, so the catalog has made it once the scan has finished.
    scan.finish();
    assert!(ready_cat.is_ready());
    assert!(fx.repaint_requested(), "ready wakeup requests a repaint to wake an idle app");
    fx.settle();
    assert!(!present(&fx, &loading), "memoized picker leaves Loading once catalog scan finishes");
    assert!(present(&fx, "Inter"), "memoized picker shows the family name once ready");
}

/// The open list announces a preview that can't be drawn once, also when a `MemoView` around the picker replays it and
/// then runs it again for the pointer, and once more when the list closes and opens, however soon.
#[trial]
fn a_memoized_picker_announces_an_unavailable_preview_once_per_opening() {
    use craft_ui::contract::{MemoProps, MemoView, Tracked};
    use craft_ui::testing::pointer::gone;
    use craft_ui::testing::{MemoRun, last_frame_memo_runs};

    #[derive(MemoProps)]
    struct MemoPicker<'a> {
        family: &'a Tracked<String>,
        #[memo_props(covered_by = "catalog_id", reason = "test keeps one catalog")]
        catalog: &'a Arc<Catalog>,
        catalog_id: u64,
    }

    fn show_picker(props: &mut MemoPicker<'_>, ui: &mut egui::Ui) {
        let mut family = props.family.as_str().to_owned();
        let _ = FontPicker::new("Font family", Bind::bound(&mut family), props.catalog).show(ui);
    }

    fn announced(fx: &Fixture) -> usize {
        let said = take_output(fx.ctx()).announcements;
        said.iter().filter(|said| said.trim_end_matches('\u{200b}') == "Preview of Inter unavailable").count()
    }

    fn replayed(fx: &Fixture) -> bool {
        let runs = last_frame_memo_runs(fx.ctx());
        !runs.is_empty() && runs.iter().all(|(_, _, run)| matches!(run, MemoRun::Replayed))
    }

    // The catalog reads the face's file, which is gone when the preview loads it.
    let root = std::env::temp_dir().join(format!("craft-font-manager-unavailable-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("a temporary font folder");
    let file = root.join("Inter-Regular.ttf");
    std::fs::write(&file, INTER_REGULAR).expect("a font file");
    let catalog = catalog_of(&[]);
    let added = catalog.add_file(&file, Source::Bundled, &Limits::default());
    std::fs::remove_dir_all(&root).expect("the font folder goes");
    assert_eq!(added.expect("a font file").len(), 1, "the catalog holds the face");

    let catalog_id = catalog.id();
    let family = Tracked::new(String::from("Inter"));
    let mut fx = Fixture::new(move |ui| {
        let props = MemoPicker { family: &family, catalog: &catalog, catalog_id };
        let _ = MemoView::new("memo_picker", props, show_picker).show(ui);
    });
    let app = craft_host::AppInfo { id: "fonts-picker-test", name: "Fonts picker test", version: "1.0" };
    fx.host(Arc::new(craft_host::Host::builder(app).jobs(Arc::new(craft_host::InlineJobs)).build()));
    fx.in_room(Room::Window);
    fx.settle();
    open(&mut fx);
    fx.idle(3);
    assert!(present(&fx, "Unavailable"), "the preview can't be drawn");
    assert_eq!(announced(&fx), 1, "the opened list announces it once");

    assert!(replayed(&fx), "the settled view replays");
    let banner = fx.by_label("Font preview: Inter").expect("the preview banner");
    fx.frame(vec![moved(banner.rect.center())]);
    assert!(!replayed(&fx), "the pointer over the list runs the view");
    fx.frame(vec![gone()]);
    fx.settle();
    assert_eq!(announced(&fx), 0, "a run after replays announces nothing while the list stays open");

    // Closed with a fade, which shows the banner over the closed list, and at once, which does not.
    for motion in [MotionMode::Full, MotionMode::Off] {
        // The new motion mode measures the list again, which shows the banner without painting it.
        fx.motion(motion).settle();
        assert_eq!(announced(&fx), 0, "the open list announces nothing more as its motion becomes {motion:?}");
        fx.key(Key::Escape, Modifiers::NONE);
        fx.key(Key::ArrowDown, Modifiers::ALT);
        fx.settle();
        assert!(present(&fx, "Unavailable"), "the list shows again under {motion:?}");
        assert_eq!(announced(&fx), 1, "the list opened again announces it again, once, under {motion:?}");
    }
}

/// Every text field 60 points high.
static HIGH_FIELDS: Adjust<FieldStyle> = Adjust::new("test.high-fields", |style, _| style.metrics.min_size.y = 60.0);

/// An app's change to its text fields reaches the picker's field.
#[trial]
fn the_picker_follows_an_apps_look_of_the_fields() {
    let heights = Rc::new(Cell::new((0.0, 0.0)));
    let (seen, catalog) = (Rc::clone(&heights), catalog_of(&[INTER_REGULAR]));
    let mut fx = Fixture::new(move |ui| {
        let height = |ui: &mut egui::Ui, label: &'static str| {
            let mut family = "Inter".to_owned();
            FontPicker::new(label, Bind::bound(&mut family), &catalog).show(ui).edit.response.rect.height()
        };
        let shared = height(ui, "Shared");
        let high = with_env(
            ui,
            |scope| {
                scope.adjust(&HIGH_FIELDS);
            },
            |ui| height(ui, "High"),
        );
        seen.set((shared, high));
    });
    fx.settle();
    let (shared, high) = heights.get();
    assert!(shared < 59.0 && (high - 60.0).abs() < 0.5, "{high} against {shared}");
}

static LARGE_BUTTONS: Adjust<FieldStyle> = Adjust::new("test.large-buttons", |style, _| style.button *= 2.0);

/// The picker's field holds its chevron at twice its side.
#[trial]
fn the_picker_holds_a_button_an_app_doubled() {
    let shown = Rc::new(Cell::new((egui::Id::NULL, egui::Rect::NOTHING)));
    let (seen, catalog) = (Rc::clone(&shown), catalog_of(&[INTER_REGULAR]));
    let mut fx = Fixture::new(move |ui| {
        let mut family = "Inter".to_owned();
        let picker = FontPicker::new("Font", Bind::bound(&mut family), &catalog);
        let response = with_env(ui, |scope| _ = scope.adjust(&LARGE_BUTTONS), |ui| picker.show(ui)).edit.response;
        seen.set((response.id, response.rect));
    });
    fx.settle();
    let (id, field) = shown.get();
    let chevron = fx.part_rect(id, PartKey::new("chevron")).expect("the chevron is shown");
    let room = field.expand(0.5);
    assert!(room.contains_rect(chevron), "{chevron:?} leaves {field:?}");
}

/// The picker's arrow lends the field the focus while the list is open, so the keys lead the list. After the pick nothing
/// has the focus, as before the press.
#[trial]
fn the_arrow_lends_the_focus_while_the_list_is_open() {
    let (mut fx, seen) = rig(catalog_of(&[INTER_REGULAR, INTER_SEMIBOLD]), Vec::new());
    let id = seen.borrow().id.expect("the picker ran");
    let arrow = fx.part_rect(id, PartKey::new("chevron")).expect("the arrow").center();
    fx.click_at(arrow).settle();
    assert_eq!(fx.focused_stop().map(|(stop, _)| stop), Some(id), "the field has the focus while the list is open");
    fx.key(Key::ArrowDown, Modifiers::NONE).key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(seen.borrow().family, "Inter", "the keys reach the list");
    assert_eq!(fx.focused_stop(), None, "the focus is back where it was");
}

/// A control inside the open list ends no loan: the field has the focus while the control is used, and after the pick
/// nothing has it, as before the press on the arrow.
#[trial]
fn a_control_in_the_list_keeps_the_loan() {
    let settings = Rc::new(RefCell::new(FontPickerSettings::default()));
    let mut fx = closed_sample_texts_rig(Rc::clone(&settings), true, Some(FontFilters::default()));
    assert_eq!(fx.focused_stop(), None, "nothing has the focus yet");
    let arrow = fx.by_label(FontPickerWords::default().list.as_str()).expect("the arrow");
    fx.click(&arrow).settle();
    let field = fx.focused_stop().expect("the field has the focus on loan");
    for control in ["Sample Text", "Word"] {
        let at = fx.by_label(control).expect("the dropdown in the list");
        fx.click(&at).settle();
        assert_eq!(fx.focused_stop(), Some(field), "{control}: the field still has the focus");
    }
    let row = fx.by_label("Inter: Abc").expect("the family's row");
    fx.click(&row).settle();
    assert!(fx.by_label("Inter: Abc").is_none(), "the pick closes the list");
    assert_eq!(fx.focused_stop(), None, "the pick gives the focus back");
}

/// The arrow of the next field takes the loan over from the picker's list, which the picker's arrow opened or its name.
/// The focus then goes back to where it was before, or to the picker that was clicked into.
#[trial]
fn the_next_fields_arrow_lends_after_the_font_list_too() {
    for by_arrow in [true, false] {
        let catalog = catalog_of(&[INTER_REGULAR, INTER_SEMIBOLD]);
        let ids = Rc::new(Cell::new((egui::Id::NULL, egui::Id::NULL)));
        let (shown, mut family, mut size) = (Rc::clone(&ids), "Inter".to_owned(), Some(12.0));
        // The size field comes first, so that the font list does not cover its arrow.
        let mut fx = Fixture::new(move |ui| {
            let presets = [8.0, 12.0, 24.0].map(|size| Entry::new(NumberPick::Number(size), format!("{size} pt")));
            let number = NumberField::new("Size", Bind::bound(&mut size)).presets(&presets).show(ui).response.id;
            let font = FontPicker::new("Font family", Bind::bound(&mut family), &catalog).show(ui).edit.response.id;
            shown.set((font, number));
        });
        fx.in_room(Room::Window);
        fx.settle();
        let (font, number) = ids.get();
        if by_arrow {
            let arrow = fx.part_rect(font, PartKey::new("chevron")).expect("the font's arrow").center();
            fx.click_at(arrow).settle();
        } else {
            open_focused(&mut fx, font);
        }
        assert!(fx.by_label("Inter").is_some(), "by the arrow {by_arrow}: the font list is open");
        let arrow = fx.part_rect(number, PartKey::new("presets")).expect("the size's arrow").center();
        fx.click_at(arrow).settle();
        assert_eq!(fx.focused_stop().map(|(stop, _)| stop), Some(number), "by the arrow {by_arrow}: the size field has the focus");
        fx.key(Key::Escape, Modifiers::NONE).settle();
        assert_eq!(fx.focused_stop().map(|(stop, _)| stop), (!by_arrow).then_some(font), "by the arrow {by_arrow}");
    }
}

/// Focuses the picker `font` and opens its list with the keyboard.
fn open_focused(fx: &mut Fixture, font: egui::Id) {
    request(fx.ctx(), FocusTarget::Id(font));
    fx.settle();
    fx.key(Key::ArrowDown, Modifiers::ALT).settle();
}

/// A pick by mouse ends the loan at once where a query is typed in the field too: a letter in the next frame is no text of
/// the field, and the pick is the only commit.
#[trial]
fn a_pick_after_a_query_ends_the_loan() {
    let (mut fx, seen) = rig(catalog_of(&[INTER_REGULAR, INTER_SEMIBOLD]), Vec::new());
    let id = seen.borrow().id.expect("the picker ran");
    let arrow = fx.part_rect(id, PartKey::new("chevron")).expect("the arrow").center();
    fx.click_at(arrow).settle();
    fx.type_text("Int").settle();
    let row = fx.by_label("Inter").expect("the query lists Inter").center();
    fx.frame(vec![moved(row)]).frame(vec![press(row)]).frame(vec![release(row)]);
    fx.frame(vec![Event::Text("v".to_owned())]).settle();
    assert_eq!(fx.focused_stop(), None, "the focus is back where it was");
    assert_eq!((seen.borrow().family.as_str(), seen.borrow().picks.len()), ("Inter", 1), "one pick, and the letter went elsewhere");
}

/// Text that an input method still composes as a row is picked is none of the family, whether the row is a family's or an
/// action's. The plain box would take it as the name of a family.
#[trial]
fn a_pick_ends_the_composition_in_the_name() {
    for action in [false, true] {
        let (mut fx, seen) = plain_rig(catalog_of(&[INTER_REGULAR]), "Inter", &[], vec![Label::from("Add Font…")], None);
        let id = seen.borrow().id.expect("the picker ran");
        let arrow = fx.part_rect(id, PartKey::new("chevron")).expect("the arrow").center();
        fx.click_at(arrow).settle();
        fx.frame(vec![Event::Ime(egui::ImeEvent::Preedit { text: "か".into(), active_range_chars: None })]).settle();
        let row = fx.by_label(if action { "Add Font…" } else { "Inter" }).expect("the row").center();
        fx.click_at(row).settle();
        fx.click_at(egui::pos2(620.0, 460.0)).settle();
        assert_eq!((seen.borrow().family.as_str(), fx.focused_stop()), ("Inter", None), "action {action}");
    }
}

/// A query typed over the family is none of its value after a pick that leaves the family as it is: of its own row, or of
/// an action's row, which shows once the query is deleted again.
#[trial]
fn a_pick_that_leaves_the_family_drops_the_query() {
    for action in [false, true] {
        let (mut fx, seen) = plain_rig(catalog_of(&[INTER_REGULAR]), "Inter", &[], vec![Label::from("Add Font…")], None);
        let id = seen.borrow().id.expect("the picker ran");
        let arrow = fx.part_rect(id, PartKey::new("chevron")).expect("the arrow").center();
        fx.click_at(arrow).settle();
        fx.key(Key::A, Modifiers::COMMAND).type_text("Int").settle();
        if action {
            fx.key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).settle();
        }
        let row = fx.by_label(if action { "Add Font…" } else { "Inter" }).expect("the row").center();
        fx.click_at(row).settle();
        assert_eq!(seen.borrow().actions.len(), usize::from(action), "action {action}: the row is taken");
        assert_eq!((seen.borrow().family.as_str(), fx.focused_stop()), ("Inter", None), "action {action}");
        fx.click_at(egui::pos2(620.0, 460.0)).settle();
        assert_eq!(seen.borrow().family, "Inter", "action {action}: after a click elsewhere");
    }
}

/// A click into the picker's name while its list is open by the arrow, or an app's request for the picker, makes the focus
/// its own: it stays there once the list is closed.
#[trial]
fn a_picker_entered_during_the_loan_keeps_the_focus() {
    for by_click in [true, false] {
        let (mut fx, seen) = rig(catalog_of(&[INTER_REGULAR, INTER_SEMIBOLD]), Vec::new());
        let id = seen.borrow().id.expect("the picker ran");
        let arrow = fx.part_rect(id, PartKey::new("chevron")).expect("the arrow");
        fx.click_at(arrow.center()).settle();
        assert_eq!(fx.focused_stop().map(|(stop, _)| stop), Some(id), "by a click {by_click}: the field has the focus on loan");
        if by_click {
            fx.click_at(arrow.center() - egui::vec2(60.0, 0.0)).settle();
        } else {
            request(fx.ctx(), FocusTarget::Id(id));
            fx.settle();
        }
        if fx.by_label("Inter").is_some() {
            fx.key(Key::Escape, Modifiers::NONE).settle();
        }
        assert_eq!(fx.focused_stop().map(|(stop, _)| stop), Some(id), "by a click {by_click}: the focus stays");
    }
}
