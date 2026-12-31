//! The Blending Options page's channel names (storytold/photocraft#14858): the Blend If entries take the host's own
//! names when it gives them, by entry ([`LayerStyleDialog::blend_if_names`]) or by channel, leaving an entry out of
//! the list without dropping its ranges ([`HostedLayerStyle::blend_if_entries`]); the Channels checks keep the channel
//! names, and an empty channel list draws no check box.

use std::cell::RefCell;
use std::ops::RangeInclusive;
use std::rc::Rc;

use craft_imaging::layer_style::{BlendIf, BlendIfRange, LayerStyle, LayerStyleDraft, LayerStylePage};
use craft_imaging::ui::layer_style::{HostedLayerStyle, LayerStyleDialog};
use craft_ui::contract::{Entry, Role};
use craft_ui::dialog::{DialogHost, DialogResult};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Key, Modifiers, Vec2};

fn strings(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

/// The Blending Options page with Blend If entries for `channels` (the host's channel indices), the Channels checks
/// named `checks`, and the Blend If names `blend_if` when given.
fn rig(checks: &[&str], blend_if: Option<&[&str]>, channels: RangeInclusive<usize>) -> Fixture {
    let mut style = LayerStyle::default();
    style.blending.channels = vec![true; checks.len()];
    style.blending.blend_if = channels.map(|channel| BlendIf { channel, this_layer: BlendIfRange::FULL, underlying: BlendIfRange::FULL }).collect();
    let mut draft = LayerStyleDraft::new(style);
    draft.page = LayerStylePage::Blending;
    let checks = strings(checks);
    let blend_if = blend_if.map(strings);
    let mut fixture = Fixture::new(move |ui| {
        let mut dialog = LayerStyleDialog::new("Layer Style", &draft, &checks);
        if let Some(names) = blend_if.as_deref() {
            dialog = dialog.blend_if_names(names);
        }
        let _ = dialog.show(ui);
    });
    fixture.room(Vec2::new(900.0, 1400.0)).settle();
    fixture
}

/// The names of the dialog's check boxes.
fn check_boxes(fixture: &Fixture) -> Vec<String> {
    fixture.by_role(Role::CHECK_BOX).iter().map(|target| fixture.tree().name_of(target.node).unwrap_or_default().to_owned()).collect()
}

/// The entry the Blend If select shows and its entries top to bottom, read by opening the list.
fn blend_if_list(fixture: &mut Fixture) -> (String, Vec<String>) {
    let select =
        fixture.by_role(Role::COMBO_BOX).into_iter().find(|t| fixture.tree().name_of(t.node) == Some("Blend If:")).expect("the Blend If select");
    let shown = fixture.tree().value_of(select.node).unwrap_or_default().to_owned();
    fixture.access(AccessActionKind::Focus, &select).idle(2);
    fixture.key(Key::Space, Modifiers::NONE).idle(3);
    let mut options = fixture.by_role(Role::LIST_BOX_OPTION);
    options.sort_by(|a, b| a.center().y.total_cmp(&b.center().y));
    let names = options.iter().map(|option| fixture.tree().name_of(option.node).unwrap_or_default().to_owned()).collect();
    (shown, names)
}

#[trial]
fn the_hosts_blend_if_names_are_used_as_given() {
    let mut fixture = rig(&["R", "G", "B"], Some(&["Gray", "Red", "Green", "Blue"]), 0..=3);
    assert_eq!(blend_if_list(&mut fixture).1, ["Gray", "Red", "Green", "Blue"]);

    // A Lab host lists its channel entries only, with no Gray put in front, and the page opens on the first.
    let mut fixture = rig(&["L", "A", "B"], Some(&["Lightness", "a", "b"]), 1..=3);
    let (shown, names) = blend_if_list(&mut fixture);
    assert_eq!(names, ["Lightness", "a", "b"]);
    assert_eq!(shown, "Lightness");
}

#[trial]
fn without_blend_if_names_the_entries_take_the_channel_names_after_gray() {
    let mut fixture = rig(&["R", "G", "B"], None, 0..=3);
    let (shown, names) = blend_if_list(&mut fixture);
    assert_eq!(names, ["Gray", "R", "G", "B"]);
    assert_eq!(shown, "Gray");

    let mut fixture = rig(&["Gray"], None, 1..=1);
    assert_eq!(blend_if_list(&mut fixture).1, ["Gray"], "a one-channel document's entry is its channel's name");
}

/// The Channels checks keep the channel names when the Blend If names differ, and an empty channel list (a Grayscale
/// host) draws no Channels check while the Blend If entry stays.
#[trial]
fn an_empty_channel_list_draws_no_channel_check_box() {
    let rgb = check_boxes(&rig(&["R", "G", "B"], Some(&["Gray", "Red", "Green", "Blue"]), 0..=3));
    assert!(["R", "G", "B"].iter().all(|name| rgb.iter().any(|shown| shown == name)), "the Channels checks: {rgb:?}");

    let mut fixture = rig(&[], Some(&["Gray"]), 1..=1);
    let mut gray = check_boxes(&fixture);
    let mut others: Vec<String> = rgb.into_iter().filter(|name| !["R", "G", "B"].contains(&name.as_str())).collect();
    gray.sort();
    others.sort();
    assert_eq!(gray, others, "the same check boxes but the Channels ones");
    assert_eq!(blend_if_list(&mut fixture).1, ["Gray"]);
}

/// The This Layer range of the Gray composite entry (channel 0): not the full range, so a reset shows.
const GRAY: BlendIfRange = BlendIfRange([10, 30, 200, 240]);

/// An RGB host's Blend If names.
const RGB: [(usize, &str); 4] = [(0, "Gray"), (1, "Red"), (2, "Green"), (3, "Blue")];

/// A Lab host's Blend If names: the channel entries only, no Gray.
const LAB: [(usize, &str); 3] = [(1, "Lightness"), (2, "a"), (3, "b")];

/// A Grayscale host's Blend If name.
const GRAYSCALE: [(usize, &str); 1] = [(0, "Gray")];

/// The hosted dialog on the Blending Options page: Channels checks named `checks`, one Blend If entry per channel in
/// `channels` (channel 0, the Gray composite, with the [`GRAY`] range), and the host's Blend If entries by channel
/// ([`HostedLayerStyle::blend_if_entries`]) named `names` when given.
fn hosted(checks: &[&str], channels: RangeInclusive<usize>, names: Option<&[(usize, &str)]>) -> HostedLayerStyle {
    let mut style = LayerStyle::default();
    style.blending.channels = vec![true; checks.len()];
    style.blending.blend_if = channels
        .map(|channel| {
            let this_layer = if channel == 0 { GRAY } else { BlendIfRange::FULL };
            BlendIf { channel, this_layer, underlying: BlendIfRange::FULL }
        })
        .collect();
    let mut draft = LayerStyleDraft::new(style);
    draft.page = LayerStylePage::Blending;
    let checks = checks.iter().map(|name| (*name).to_owned()).collect();
    let hosted = HostedLayerStyle::new("Layer Style", draft, checks);
    match names {
        Some(names) => hosted.blend_if_entries(names.iter().map(|(channel, name)| Entry::new(*channel, (*name).to_owned())).collect()),
        None => hosted,
    }
}

fn open(dialog: HostedLayerStyle) -> (Fixture, Rc<RefCell<DialogHost>>) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    host.borrow_mut().open(dialog);
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1200.0, 1400.0)).idle(10);
    (fixture, host)
}

/// The node of `role` named `label`.
fn find(fixture: &Fixture, role: Role, label: &str) -> Option<Target> {
    fixture.by_role(role).into_iter().find(|target| fixture.tree().name_of(target.node) == Some(label))
}

#[trial]
fn the_blend_if_list_reads_the_hosts_names_and_the_checks_keep_the_channel_names() {
    let (mut rgb, _) = open(hosted(&["R", "G", "B"], 0..=3, Some(&RGB)));
    let checks = check_boxes(&rgb);
    for name in ["R", "G", "B"] {
        assert!(checks.iter().any(|check| check == name), "a Channels check named {name}: {checks:?}");
    }
    assert!(!checks.iter().any(|check| check == "Red"), "the checks do not take the Blend If names: {checks:?}");
    let (shown, names) = blend_if_list(&mut rgb);
    assert_eq!(names, ["Gray", "Red", "Green", "Blue"]);
    assert_eq!(shown, "Gray");

    let cmyk: [(usize, &str); 5] = [(0, "Gray"), (1, "Cyan"), (2, "Magenta"), (3, "Yellow"), (4, "Black")];
    let (mut cmyk, _) = open(hosted(&["C", "M", "Y", "K"], 0..=4, Some(&cmyk)));
    assert_eq!(blend_if_list(&mut cmyk).1, ["Gray", "Cyan", "Magenta", "Yellow", "Black"]);
}

/// A Lab style keeps its Gray composite entry; the host leaves it out of the list, and the page opens on Lightness.
#[trial]
fn a_lab_list_has_no_gray_entry_and_opens_on_lightness() {
    let (mut fixture, _) = open(hosted(&["L", "A", "B"], 0..=3, Some(&LAB)));
    let checks = check_boxes(&fixture);
    for name in ["L", "A", "B"] {
        assert!(checks.iter().any(|check| check == name), "a Channels check named {name}: {checks:?}");
    }
    let (shown, names) = blend_if_list(&mut fixture);
    assert_eq!(names, ["Lightness", "a", "b"]);
    assert_eq!(shown, "Lightness", "the page opens on Lightness, not on the unlisted Gray entry");
}

/// The select reports the picked entry's place in the style: `a` is entry 2, after the unlisted Gray and Lightness.
#[trial]
fn picking_a_lab_entry_reports_its_index_in_the_style() {
    let (mut fixture, host) = open(hosted(&["L", "A", "B"], 0..=3, Some(&LAB)));
    blend_if_list(&mut fixture);
    let a = find(&fixture, Role::LIST_BOX_OPTION, "a").expect("the a entry");
    fixture.click(&a).settle();
    let channel = host.borrow().get::<HostedLayerStyle>().map(|dialog| dialog.draft().blend_if_channel);
    assert_eq!(channel, Some(2));
    assert_eq!(blend_if_list(&mut fixture).0, "a");
}

/// A channel the host repeats is listed once, under its first name.
#[trial]
fn a_repeated_channel_is_listed_once() {
    let repeated = [(1, "A"), (1, "A2"), (2, "B")];
    let (mut fixture, _) = open(hosted(&["L", "A", "B"], 0..=3, Some(&repeated)));
    assert_eq!(blend_if_list(&mut fixture), ("A".to_owned(), vec!["A".to_owned(), "B".to_owned()]));
}

/// The bars of the opening Lab page edit Lightness (entry 1), and OK returns the style with
/// the unlisted Gray range as it was.
#[trial]
fn lightness_edits_its_own_range_and_ok_keeps_the_gray_range() {
    let (mut fixture, host) = open(hosted(&["L", "A", "B"], 0..=3, Some(&LAB)));
    let black = find(&fixture, Role::SLIDER, "This Layer, Black low, This Layer low").expect("the This Layer black handle");
    fixture.drag(&black, Vec2::new(40.0, 0.0)).settle();
    let ok = fixture.by_label("OK").expect("the OK button");
    fixture.click(&ok).idle(4);
    let answer = host.borrow_mut().take::<HostedLayerStyle>().and_then(DialogResult::ok).expect("OK returns the style");
    let blend_if = &answer.style.blending.blend_if;
    assert_eq!(blend_if.iter().map(|entry| entry.channel).collect::<Vec<_>>(), vec![0, 1, 2, 3], "every entry stays in the style");
    assert_eq!(blend_if[0].this_layer, GRAY, "the unlisted Gray range is kept");
    assert_ne!(blend_if[1].this_layer, BlendIfRange::FULL, "the drag edited Lightness");
    assert_eq!(blend_if[2].this_layer, BlendIfRange::FULL, "a is untouched");
    assert_eq!(blend_if[3].this_layer, BlendIfRange::FULL, "b is untouched");
}

/// A Grayscale host passes no channel names: the "Channels:" label stays with no check under it, and Blend If lists
/// the one Gray entry.
#[trial]
fn a_grayscale_page_shows_the_channels_label_without_a_check() {
    let (rgb, _) = open(hosted(&["R", "G", "B"], 0..=3, Some(&RGB)));
    let (mut gray, _) = open(hosted(&[], 0..=0, Some(&GRAYSCALE)));
    let (with_channels, without) = (check_boxes(&rgb), check_boxes(&gray));
    assert_eq!(without.len() + 3, with_channels.len(), "only the three Channels checks are gone: {with_channels:?} {without:?}");
    assert!(!without.iter().any(|check| check == "Gray"), "no Gray check: {without:?}");
    assert!(gray.texts().iter().any(|text| text.text == "Channels:"), "the Channels label still shows");
    let (shown, names) = blend_if_list(&mut gray);
    assert_eq!(names, ["Gray"]);
    assert_eq!(shown, "Gray");
}
