//! The Crop bar's ratio fields: typed values held to their range and reported for the host's alert.

use craft_behavior::geometry::CropBox;
use craft_behavior::kurbo::{Rect, Size};
use craft_draw::ui::crop::{
    CropBar, CropDocKey, CropDocument, CropLength, CropPresetChoice, CropPresetList, CropRatio, CropSettings, CropSizeFields, CropTool,
    CropUserPreset, RATIO_MAX, RATIO_MIN, ResolutionUnit,
};
use craft_host::{AppInfo, Host as AppHost};
use craft_ui::bars::{Bar, BarKind};
use craft_ui::contract::{Role, ShowContainer as _};
use craft_ui::runtime::env::{Env, InchSpelling, UnitKind};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::RangeAlert;
use egui::{Key, Modifiers};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

struct Host {
    settings: CropSettings,
    alerts: Vec<RangeAlert>,
}

pub(super) fn type_into(fixture: &mut Fixture, label: &str, text: &str) {
    let field = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} field"));
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND);
    if text.is_empty() {
        fixture.key(Key::Backspace, Modifiers::NONE);
    } else {
        fixture.type_text(text);
    }
    fixture.key(Key::Enter, Modifiers::NONE).settle();
}

#[trial]
fn a_ratio_typed_past_its_range_keeps_the_nearest_end_and_reports_it() {
    let host = Rc::new(RefCell::new(Host { settings: CropSettings::default(), alerts: Vec::new() }));
    let shown = Rc::clone(&host);
    let document = CropDocument::new(CropDocKey::new(1), Size::new(800.0, 600.0), 72.0);
    let mut fixture = Fixture::new(move |ui| {
        let mut held = shown.borrow_mut();
        let Host { settings, alerts } = &mut *held;
        Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
            let out = CropBar::new(settings, &document).show(ui);
            alerts.extend(out.out_of_range);
        });
    });
    fixture.settle();
    let width = |host: &Rc<RefCell<Host>>| host.borrow().settings.ratio_fields[0];

    type_into(&mut fixture, "Width", "1.5");
    assert!(host.borrow().alerts.is_empty(), "a ratio inside the range raises no alert");
    let in_range = width(&host);

    type_into(&mut fixture, "Width", "0.125");
    let low = width(&host);
    assert!(low < in_range, "a ratio below the range changes the field, got {low}");
    assert!((low - RATIO_MIN).abs() < 1e-9, "a ratio below the range keeps the lowest end, got {low}");
    assert_eq!(host.borrow().alerts.len(), 1, "a ratio below the range is reported once");
    assert!(host.borrow().alerts[0].range.contains(&low), "the alert names a range holding the kept value");

    type_into(&mut fixture, "Width", "300001");
    let high = width(&host);
    assert!((high - RATIO_MAX).abs() < 1e-9, "a ratio above the range keeps the highest end, got {high}");
    assert_eq!(host.borrow().alerts.len(), 2, "a ratio above the range is reported once");

    type_into(&mut fixture, "Width", "");
    let unset = CropSettings::default().ratio_fields[0];
    assert!((width(&host) - unset).abs() < 1e-9, "an empty field is no value, got {}", width(&host));
    assert_eq!(host.borrow().alerts.len(), 2, "an empty field raises no alert");
}

/// Settings that the app sets while a ratio is typed stay, also when Escape follows.
#[trial]
fn settings_that_the_app_sets_during_a_typed_ratio_stay() {
    let settings = Rc::new(RefCell::new(CropSettings::default()));
    let shown = Rc::clone(&settings);
    let document = || CropDocument::new(CropDocKey::new(1), Size::new(800.0, 600.0), 72.0);
    let shown_document = document();
    let mut fixture = Fixture::new(move |ui| {
        let mut settings = shown.borrow_mut();
        Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
            let _ = CropBar::new(&mut settings, &shown_document).show(ui);
        });
    });
    fixture.settle();
    let width = fixture.by_label("Width").expect("the Width field");
    fixture.click(&width).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("3").settle();
    assert_ne!(*settings.borrow(), CropSettings::default(), "the typed ratio applies");
    let mut app = CropSettings::default();
    assert!(app.choose(CropPresetChoice::SizePreset(0), &document(), &[]), "the app picks a size preset");
    *settings.borrow_mut() = app.clone();
    fixture.settle();
    assert_eq!(*settings.borrow(), app, "the settings of the app stay");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(*settings.borrow(), app, "and Escape leaves them");
}

/// Escape in the open preset list puts back the ratio, the ratio fields and the size from before, and the Selection
/// entry when the list opened on it, also when the settings are the same.
#[trial]
fn escape_in_the_crop_preset_list_puts_the_settings_and_the_entry_back() {
    let sized = CropSettings { ratio: CropRatio::Size, ratio_fields: [3.0, 7.0], ..CropSettings::default() };
    let free = CropSettings { ratio: CropRatio::Free, ratio_fields: [0.0, 0.0], ..CropSettings::default() };
    for (start, selection) in [(sized, false), (free, true)] {
        let case = format!("{:?}, Selection chosen: {selection}", start.ratio);
        let held = Rc::new(RefCell::new((start.clone(), selection)));
        let shown = Rc::clone(&held);
        let document = CropDocument::new(CropDocKey::new(1), Size::new(800.0, 600.0), 72.0);
        let mut fixture = Fixture::new(move |ui| {
            let mut held = shown.borrow_mut();
            let (settings, chosen) = &mut *held;
            let out = CropPresetList::new(settings, &document).selection_entry(true).selection_chosen(*chosen).show(ui);
            assert!(!out.selection, "no test picks the Selection entry");
            if let Some(change) = out.ratio {
                // A canceled choice goes back to the selection's frame, as `CropTool::cancel_refit` does.
                *chosen = change.cancelled;
            }
        });
        fixture.settle();
        let list = fixture.by_role(Role::COMBO_BOX)[0];
        fixture.click(&list).settle();
        fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
        assert_ne!(*held.borrow(), (start.clone(), selection), "{case}: the arrow key applies the next entry");
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        assert_eq!(*held.borrow(), (start, selection), "{case}: Escape puts them back");
    }
}

/// Escape in the preset list of the bar puts back the stored ratio, which the bar shows empty while Selection is chosen.
#[trial]
fn escape_in_the_preset_list_of_the_bar_puts_the_stored_ratio_back() {
    let start = CropSettings { ratio_fields: [3.0, 7.0], ..CropSettings::default() };
    let held = Rc::new(RefCell::new((start.clone(), true)));
    let shown = Rc::clone(&held);
    let document = CropDocument::new(CropDocKey::new(1), Size::new(800.0, 600.0), 72.0);
    let mut fixture = Fixture::new(move |ui| {
        let mut held = shown.borrow_mut();
        let (settings, chosen) = &mut *held;
        Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
            let out = CropBar::new(settings, &document).selection_entry(true).selection_chosen(*chosen).show(ui);
            if let Some(change) = out.ratio {
                *chosen = change.cancelled;
            }
        });
    });
    fixture.room(egui::vec2(2400.0, 200.0)).settle();
    assert_eq!(*held.borrow(), (start.clone(), true), "showing the bar changes nothing");
    let list = fixture.by_role(Role::COMBO_BOX)[0];
    fixture.click(&list).settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert!(!held.borrow().1, "the arrow key applies the next entry");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(*held.borrow(), (start, true));
}

/// Escape during a typed W or Resolution puts back the stored length, with its unit and every digit, and the resolution.
#[trial]
fn escape_in_a_size_field_puts_the_stored_size_back() {
    let size =
        CropSizeFields { width: Some(CropLength::new(2.123_456, UnitKind::Inches)), resolution: "300".to_owned(), ..CropSizeFields::default() };
    let start = CropSettings { ratio: CropRatio::Size, size, ..CropSettings::default() };
    for (label, typed) in [("Width", "5"), ("Width", "5 cm"), ("Resolution", "150")] {
        let (mut fixture, host) = strict_bar(start.clone(), "en");
        let field = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} field"));
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text(typed).settle();
        assert_ne!(host.borrow().settings, start, "{label}: {typed} applies while it is typed");
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        assert_eq!(host.borrow().settings, start, "{label}: Escape takes {typed} back");
    }
}

/// Escape leaves a length that the app sets during the typing, also when only its unit differs from the typed one.
#[trial]
fn a_length_that_the_app_sets_in_another_unit_during_the_typing_stays() {
    let sized = |length| {
        let size = CropSizeFields { width: Some(length), resolution: "300".to_owned(), ..CropSizeFields::default() };
        CropSettings { ratio: CropRatio::Size, size, ..CropSettings::default() }
    };
    let (mut fixture, host) = strict_bar(sized(CropLength::new(2.0, UnitKind::Inches)), "en");
    let field = fixture.by_label("Width").expect("the Width field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("5").settle();
    assert_eq!(host.borrow().settings, sized(CropLength::new(5.0, UnitKind::Inches)), "the typed length applies");
    let app = sized(CropLength::new(5.0, UnitKind::Centimetres));
    host.borrow_mut().settings = app.clone();
    fixture.settle();
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(host.borrow().settings, app, "the length of the app stays");
}

/// Escape puts the ratio back also when a preset of the user has the ratio that the open preset list previews.
#[trial]
fn escape_in_the_crop_preset_list_puts_the_ratio_back_after_an_entry_that_a_user_preset_repeats() {
    let start = CropSettings { ratio: CropRatio::Sides { width: 16.0, height: 9.0 }, ratio_fields: [16.0, 9.0], ..CropSettings::default() };
    let held = Rc::new(RefCell::new((start.clone(), Vec::<CropUserPreset>::new())));
    let shown = Rc::clone(&held);
    let document = CropDocument::new(CropDocKey::new(1), Size::new(800.0, 600.0), 72.0);
    let mut fixture = Fixture::new(move |ui| {
        let mut held = shown.borrow_mut();
        let (settings, presets) = &mut *held;
        let _ = CropPresetList::new(settings, &document).user_presets(presets).show(ui);
    });
    fixture.settle();
    for case in ["no preset of the user", "a preset with the same ratio"] {
        let list = fixture.by_role(Role::COMBO_BOX)[0];
        fixture.click(&list).settle();
        fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
        let applied = held.borrow().0.ratio;
        assert_ne!(applied, start.ratio, "{case}: the arrow key applies the entry above");
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        assert_eq!(held.borrow().0, start, "{case}");
        held.borrow_mut().1 = vec![CropUserPreset::new("Mine", applied, CropSizeFields::default())];
        fixture.settle();
    }
}

/// One value of the size that the app sets while the preset list previews a size preset stays, and Escape puts back every
/// other value and the ratio. This includes a value with which the size matches no preset, and the unit of an empty field.
#[trial]
fn one_value_of_the_size_that_the_app_sets_under_the_preset_list_stays() {
    let size = CropSizeFields {
        width: Some(CropLength::new(2.0, UnitKind::Inches)),
        height: Some(CropLength::new(3.0, UnitKind::Inches)),
        resolution: "72".to_owned(),
        ..CropSizeFields::default()
    };
    // 16 : 9 is the last ratio of the list, and the first size preset follows it.
    let ratio = CropRatio::Sides { width: 16.0, height: 9.0 };
    let start = CropSettings { ratio, ratio_fields: [16.0, 9.0], size, ..CropSettings::default() };
    type SizeChange = fn(&mut CropSizeFields);
    let cases: [(&str, SizeChange); 4] = [
        ("the unit of an empty width", |size| size.width_unit = Some(UnitKind::Centimetres)),
        ("the unit of an empty height", |size| size.height_unit = Some(UnitKind::Centimetres)),
        ("the width", |size| size.width = Some(CropLength::new(9.0, UnitKind::Inches))),
        ("the resolution", |size| (size.resolution, size.resolution_unit) = ("50".to_owned(), ResolutionUnit::PixelsPerCentimetre)),
    ];
    for (case, app) in cases {
        let (mut fixture, host) = strict_bar(start.clone(), "en");
        let list = fixture.by_role(Role::COMBO_BOX)[0];
        fixture.click(&list).settle();
        fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
        let picked = host.borrow().settings.clone();
        assert_eq!(picked.ratio, CropRatio::Size, "{case}: the arrow key applies a size preset");
        assert!(picked.size.width != start.size.width && picked.size.height != start.size.height, "{case}");
        app(&mut host.borrow_mut().settings.size);
        fixture.settle();
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        let mut left = start.clone();
        app(&mut left.size);
        assert_eq!(host.borrow().settings, left, "{case}");
    }
}

/// A value that the app sets beside the one that an edit shows stays after Escape, which takes back the edit alone: the other
/// side of a typed or previewed ratio, the unit of a typed resolution, the resolution under an open unit list and the size
/// under an open preset list. The side that comes back has every digit.
#[trial]
fn a_value_that_the_app_sets_beside_the_edited_one_stays() {
    /// What begins the edit: text typed into a field, or a list's next entry.
    enum Edit {
        Typed(&'static str, &'static str),
        Next(&'static str),
    }
    let sized = |resolution: &str, unit| {
        let size = CropSizeFields { resolution: resolution.to_owned(), resolution_unit: unit, ..CropSizeFields::default() };
        CropSettings { ratio: CropRatio::Size, ratio_fields: [3.0, 7.0], size, ..CropSettings::default() }
    };
    let (inch, centimetre) = (ResolutionUnit::PixelsPerInch, ResolutionUnit::PixelsPerCentimetre);
    type Change = fn(&mut CropSettings);
    let resolution: Change = |settings| settings.size.resolution = "50".to_owned();
    let sides = |width, height| CropSettings { ratio: CropRatio::Sides { width, height }, ratio_fields: [width, height], ..CropSettings::default() };
    let cases: [(&str, CropSettings, Edit, Change, CropSettings); 6] = [
        (
            "the height of a ratio whose width has more decimals than the field shows",
            sides(1.234_56, 600.0),
            Edit::Typed("Width", "3"),
            |settings| settings.set_ratio_field(1, 9.0),
            sides(1.234_56, 9.0),
        ),
        // 2 : 3 follows 5 : 7 in the list.
        ("the height of a previewed ratio", sides(5.0, 7.0), Edit::Next(""), |settings| settings.set_ratio_field(1, 9.0), sides(5.0, 9.0)),
        (
            "the height of a ratio whose width is typed",
            CropSettings::default(),
            Edit::Typed("Width", "3"),
            |settings| settings.set_ratio_field(1, 5.0),
            CropSettings { ratio_fields: [0.0, 5.0], ..CropSettings::default() },
        ),
        (
            "the unit of a typed resolution",
            sized("300", inch),
            Edit::Typed("Resolution", "150"),
            |settings| settings.size.resolution_unit = ResolutionUnit::PixelsPerCentimetre,
            sized("150", centimetre),
        ),
        // 50 pixels per centimetre are 127 pixels per inch.
        ("the resolution under the open unit list", sized("300", inch), Edit::Next("Resolution unit"), resolution, sized("127", inch)),
        ("the size under the open preset list", sized("300", inch), Edit::Next(""), resolution, sized("50", inch)),
    ];
    for (case, start, edit, app, left) in cases {
        let (mut fixture, host) = strict_bar(start.clone(), "en");
        match edit {
            Edit::Typed(label, text) => {
                let field = fixture.by_label(label).unwrap_or_else(|| panic!("{case}: the {label} field"));
                fixture.click(&field).settle();
                fixture.key(Key::A, Modifiers::COMMAND).type_text(text).settle();
            }
            Edit::Next(label) => {
                let lists = fixture.by_role(Role::COMBO_BOX);
                let list = lists.into_iter().find(|list| fixture.tree().name_of(list.node).is_some_and(|name| name.starts_with(label)));
                fixture.click(&list.unwrap_or_else(|| panic!("{case}: the list"))).settle();
                fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
            }
        }
        assert_ne!(host.borrow().settings, start, "{case}: the edit applies");
        app(&mut host.borrow_mut().settings);
        fixture.settle();
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        assert_eq!(host.borrow().settings, left, "{case}");
    }
}

struct Strict {
    settings: CropSettings,
    out_of_range: Vec<RangeAlert>,
    invalid: Vec<RangeAlert>,
}

/// The bar over `settings`, under the `locale`'s number format, collecting the range and the invalid-entry reports.
fn strict_bar(settings: CropSettings, locale: &str) -> (Fixture, Rc<RefCell<Strict>>) {
    let host = Rc::new(RefCell::new(Strict { settings, out_of_range: Vec::new(), invalid: Vec::new() }));
    let shown = Rc::clone(&host);
    let document = CropDocument::new(CropDocKey::new(1), Size::new(800.0, 600.0), 72.0);
    let mut fixture = Fixture::new(move |ui| {
        let mut held = shown.borrow_mut();
        let Strict { settings, out_of_range, invalid } = &mut *held;
        Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
            let out = CropBar::new(settings, &document).show(ui);
            out_of_range.extend(out.out_of_range);
            invalid.extend(out.invalid_entry);
        });
    });
    let catalogs = if locale == "en" { Vec::new() } else { vec![(locale.to_owned(), String::new(), String::new())] };
    let (i18n, _) = craft_i18n::I18n::from_owned(catalogs, &[locale]);
    i18n.set_format(craft_i18n::Format::from_tag(locale));
    fixture.host(Arc::new(AppHost::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).build()));
    // Room for every cell, so none goes to the bar's overflow menu.
    fixture.room(egui::vec2(2400.0, 200.0)).settle();
    (fixture, host)
}

/// photocraft#19767: a ratio typed with the region's other decimal mark is no group mark: the field keeps the number
/// in front of it and reports an invalid entry, in both a dot and a comma region; the region's own mark is a decimal.
#[trial]
fn a_ratio_with_the_other_decimal_mark_keeps_its_leading_number_and_reports_an_invalid_entry() {
    for (locale, decimal, other) in [("en", '.', ','), ("de", ',', '.')] {
        let (mut fixture, host) = strict_bar(CropSettings::default(), locale);
        let width = |host: &Rc<RefCell<Strict>>| host.borrow().settings.ratio_fields[0];
        type_into(&mut fixture, "Width", &format!("3{decimal}25"));
        assert!((width(&host) - 3.25).abs() < 1e-9, "{locale}: the region's mark is a decimal, got {}", width(&host));
        assert!(host.borrow().invalid.is_empty(), "{locale}: the region's mark is no invalid entry");
        for (typed, reports) in [(format!("2{other}5"), 1), (format!("1{other}500"), 2)] {
            type_into(&mut fixture, "Width", &typed);
            let kept = width(&host);
            assert!((kept - typed[..1].parse::<f64>().unwrap_or_default()).abs() < 1e-9, "{locale}: {typed} keeps its leading number, got {kept}");
            let held = host.borrow();
            assert_eq!(held.invalid.len(), reports, "{locale}: {typed} is reported once, in the pass it committed");
            assert!(
                held.invalid[reports - 1].range.contains(&RATIO_MIN) && held.invalid[reports - 1].range.contains(&RATIO_MAX),
                "{locale}: the report names the ratio range"
            );
            assert!(held.out_of_range.is_empty(), "{locale}: {typed} raises no range alert");
        }
    }
}

/// photocraft#32966: a ratio typed as a length keeps its number unconverted, with no alert, and relative input with a
/// unit applies to the value the edit started from; text without a number, or a percentage, leaves the field as it was.
#[trial]
fn a_ratio_with_a_length_unit_keeps_its_number() {
    let (mut fixture, host) = strict_bar(CropSettings::default(), "en");
    for (typed, kept) in [("400 px", 400.0), ("10 cm", 10.0), ("abc", 10.0), ("+5 px", 15.0), ("*2 cm", 30.0), ("50%", 30.0)] {
        type_into(&mut fixture, "Width", typed);
        let held = host.borrow();
        assert!((held.settings.ratio_fields[0] - kept).abs() < 1e-9, "after {typed}: {:?}", held.settings.ratio_fields);
        assert!(held.invalid.is_empty() && held.out_of_range.is_empty(), "{typed} raises no alert");
    }
}

/// photocraft#32966: where inches are spelled with the inch mark, a ratio typed with it keeps its number too.
#[trial]
fn a_ratio_with_the_inch_mark_keeps_its_number() {
    let (mut fixture, host) = strict_bar(CropSettings::default(), "en");
    fixture.root_value(InchSpelling::Mark);
    fixture.settle();
    for (typed, kept) in [("3″", 3.0), ("4 in", 4.0)] {
        type_into(&mut fixture, "Width", typed);
        let held = host.borrow();
        assert!((held.settings.ratio_fields[0] - kept).abs() < 1e-9, "after {typed}: {:?}", held.settings.ratio_fields);
        assert!(held.invalid.is_empty() && held.out_of_range.is_empty(), "{typed} raises no alert");
    }
}

/// photocraft#19767: W reads the region's decimal mark only, the number in front of the other mark kept in the field's
/// unit; Resolution still reads the other mark as a group mark.
#[trial]
fn w_with_the_other_decimal_mark_keeps_its_leading_number_and_resolution_still_groups() {
    let size = CropSizeFields { width: Some(CropLength::new(2.0, UnitKind::Inches)), ..CropSizeFields::default() };
    let settings = CropSettings { ratio: CropRatio::Size, size, ..CropSettings::default() };
    let (mut fixture, host) = strict_bar(settings, "en");
    let width = |host: &Rc<RefCell<Strict>>| host.borrow().settings.size.width;

    type_into(&mut fixture, "Width", "12.345 in");
    assert_eq!(width(&host).map(|w| w.unit), Some(UnitKind::Inches), "a decimal entry keeps the unit");
    assert!(width(&host).is_some_and(|w| (w.value - 12.345).abs() < 1e-9), "the region's mark is a decimal: {:?}", width(&host));
    assert!(host.borrow().invalid.is_empty(), "the region's mark is no invalid entry");

    type_into(&mut fixture, "Width", "1,000 px");
    let kept = width(&host);
    assert!(kept.is_some_and(|w| w.unit == UnitKind::Inches && (w.value - 1.0).abs() < 1e-9), "1,000 px keeps 1 in the field's inches: {kept:?}");
    assert_eq!(host.borrow().invalid.len(), 1, "the entry is reported once");
    assert_eq!(host.borrow().invalid[0].unit_kind, Some(UnitKind::Inches), "the report words the range in the field's unit");

    type_into(&mut fixture, "Resolution", "1,200");
    assert_eq!(host.borrow().settings.size.resolution, "1200", "Resolution reads the other mark as a group mark");
    assert_eq!(host.borrow().invalid.len(), 1, "Resolution raises no invalid entry");
}

/// The bar over a tool, wired as an app wires them.
struct Swap {
    settings: CropSettings,
    tool: CropTool,
    document: CropDocument,
}

#[trial]
fn the_swap_button_uses_the_space_there_is_and_a_second_click_gives_the_frame_back() {
    // photocraft#32929: each click fitted the swapped ratio inside the frame, which got smaller every time.
    let canvas = Size::new(800.0, 500.0);
    let document = CropDocument::new(CropDocKey::new(1), canvas, 72.0);
    let host = Rc::new(RefCell::new(Swap { settings: CropSettings::default(), tool: CropTool::new(), document }));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let units = Env::of(ui).units();
        let mut held = shown.borrow_mut();
        let Swap { settings, tool, document } = &mut *held;
        Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
            let Some(change) = CropBar::new(settings, document).show(ui).ratio else { return };
            if change.swapped {
                tool.swap_frame(settings, document, &units);
            } else {
                tool.refit(settings, document, &units, change.editing);
            }
        });
    });
    let mut size = CropSizeFields::default();
    (size.width, size.height) = (Some(CropLength::new(300.0, UnitKind::Pixels)), Some(CropLength::new(200.0, UnitKind::Pixels)));
    let fitted = CropBox::upright(Rect::new(200.0, 0.0, 600.0, 500.0));
    let moved = CropBox::upright(Rect::new(40.0, 0.0, 790.0, 500.0));
    // A frame fitted to a selection is not the untouched one: only the canvas counts.
    let selection = Rect::new(150.0, 100.0, 650.0, 400.0);
    let in_selection = CropBox::upright(Rect::new(280.0, 100.0, 520.0, 400.0));
    // Delete Cropped Pixels is on, the default: a frame that turns past the canvas is not cut to it.
    assert!(host.borrow().settings.delete_pixels);
    // The ratio, the frame, the selection, and whether the frame is the untouched one the ratio fitted to the canvas.
    for (ratio, frame, selection, untouched) in [
        (CropRatio::sides(4.0, 5.0), fitted, None, true),
        (CropRatio::sides(3.0, 2.0), moved, None, false),
        (CropRatio::Size, moved, None, false),
        (CropRatio::sides(4.0, 5.0), in_selection, Some(selection), false),
    ] {
        {
            let mut host = host.borrow_mut();
            host.settings.ratio = ratio;
            host.settings.size = size.clone();
            host.document = document.selection(selection);
            // A new tool: the swap a case before remembers would answer this one's first click.
            host.tool = CropTool::new();
            host.tool.crop_to(frame);
        }
        fixture.settle();
        let mut click = || {
            let button = fixture.by_label("Swaps height and width").expect("the swap button");
            fixture.click(&button).settle();
            host.borrow().tool.frame().expect("a frame")
        };
        let once = click();
        let (was, now) = (frame.rect.size(), once.rect.size());
        assert!((now.width / now.height - was.height / was.width).abs() < 1e-6, "{ratio:?}: the ratio is swapped, got {once:?}");
        assert!(now.area() >= was.area() - 1e-6, "{ratio:?}: the frame never gets smaller, got {once:?}");
        if untouched {
            assert!((now.height - canvas.height).abs() < 1e-6, "{ratio:?}: the untouched frame fills the canvas again, got {once:?}");
        } else {
            assert!((once.center() - frame.center()).hypot() < 1e-6, "{ratio:?}: turned about its centre, got {once:?}");
            assert!((now.width - was.height).abs() < 1e-6, "{ratio:?}: turned, not refitted, got {once:?}");
        }
        assert_eq!(click(), frame, "{ratio:?}: the second click gives the frame back");
    }
}
