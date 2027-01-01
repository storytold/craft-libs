//! The keyboard pane, the set row's buttons and the shortcut column keep the look the dialog had before the port: readable keys
//! beside the clicked key's shortcuts, filled keys and a legend in the same fills, framed set buttons, and the add button right
//! after the chips of every row.

use craft_keymap::{Binding, CommandDef, Keymap, Platform, Profiles, Scope, Scopes};
use craft_menu::shortcuts::{CapFill, KeyboardPlace};
use craft_ui::contract::Role;
use craft_ui::testing::{Target, trial};
use egui::Shape;

use super::fixture::{self, Rig};

/// The pane as an app opens it: a size of its own in the rig's 1000 by 700 point window. The pane takes the height its
/// width gives the keys.
fn pane_like_an_app(options: &mut craft_menu::shortcuts::Options) {
    options.keyboard = true;
    options.size = Some(egui::vec2(900.0, 620.0));
}

/// The key named `name` on the pane (its node is a button of that name).
fn cap(rig: &Rig, name: &str) -> Target {
    rig.named(name, Role::BUTTON)
}

/// The pane `width` points wide, with the height of one control and a key's rect: the footer's OK is a control.
fn pane(width: f32) -> (f32, egui::Rect) {
    let rig = Rig::tuned(Platform::Windows, |options| {
        options.keyboard = true;
        options.size = Some(egui::vec2(width, 620.0));
    });
    (rig.named("OK", Role::BUTTON).rect.height(), cap(&rig, "Q").rect)
}

/// The rects of the painted rectangles that have a fill.
fn filled(shapes: &[Shape]) -> Vec<(egui::Rect, egui::Color32)> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Rect(rect) if rect.fill.a() > 0 => Some((rect.visual_bounding_rect(), rect.fill)),
            _ => None,
        })
        .collect()
}

/// With the keyboard pane on, a key is readable (at least a control tall and wide) and the clicked key's shortcuts stand
/// beside the whole block of keys, not between them.
#[trial]
fn the_keyboard_keeps_readable_keys_beside_the_key_list() {
    let rig = Rig::tuned(Platform::Windows, pane_like_an_app);
    let q = cap(&rig, "Q").rect;
    assert!(q.width() >= 24.0 && q.height() >= 24.0, "a key stays readable: {q:?}");
    let hint = rig.fixture.texts().iter().find(|text| text.text.starts_with("Click a key")).expect("the hint").rect;
    // Q starts 1.5 units in and the block is 18.5 units wide, so the block ends 17 key widths past Q's left edge.
    assert!(hint.left() > q.left() + 17.0 * q.width(), "the hint stands beside the whole block of keys (a key is {q:?}): {hint:?}");
}

/// The keys keep their proportions in the room the app gives the pane: a wider pane is taller, so its keys stand above one
/// control's height rather than staying one control high however wide the dialog is.
///
/// Both dialogs keep the pane's two columns beside each other, so the keys take the same share of the room in each and
/// the wider one draws the taller keys. A `Grid` stacks its columns only when their least widths do not fit: the caps
/// ask for 18.5 control heights (444 points at the compact preset's 24 point control) and the shortcut column for its
/// hint's readable least, which a 700 point dialog's 684 points of room (its two 8 point pads taken off) leaves well
/// inside. A stacked grid would give the caps the whole width instead, and they would come out wider, and so taller,
/// in the narrower dialog.
#[trial]
fn a_wider_pane_is_taller_and_its_keys_stand_above_a_control() {
    let (control, narrow) = pane(700.0);
    let (_, wide) = pane(950.0);
    assert!(wide.height() > narrow.height(), "a wider pane draws taller keys: {:?} against {:?}", wide, narrow);
    assert!(wide.height() > control, "the keys stand above one control's height: {:?} against {control}", wide);
}

/// A key names each command that holds it, and so do the links beside the keys: two commands of one label with their
/// menus if they have any, and one whose label no other holder has by the label alone.
#[trial]
fn a_key_two_commands_of_one_name_hold_names_both() {
    let command = |id: &str, label: &str, key: &str| CommandDef::new(id, label, Scope::app()).with_default(Binding::parse(key).expect("a key"));
    let run = |id: &str, folder: &str| command(id, "Run", "J").with_path(["File", folder, "Run"].map(str::to_owned).to_vec());
    let catalog = vec![
        run("script.print", "Print"),
        run("script.web", "Web"),
        command("page.reload", "Reload", "J"),
        command("window.reload", "Reload", "J"),
        command("file.place", "Place", "J").with_path(["File", "Place"].map(str::to_owned).to_vec()),
    ];
    let mut options = fixture::options();
    pane_like_an_app(&mut options);
    let mut rig = Rig::new(Keymap::new(catalog, Scopes::new(), Platform::Windows), options, None);
    let keys = rig.names_with(Role::BUTTON, "J: ");
    let name = "J: File › Print › Run, File › Web › Run, Reload, Reload, Place";
    assert!(keys.iter().any(|key| key == name), "{keys:?}");

    rig.click(name);
    let mut links = rig.names_with(Role::LINK, "");
    links.retain(|link| ["Run", "Reload", "Place"].iter().any(|label| link.ends_with(label)));
    links.sort();
    assert_eq!(links, ["File › Print › Run", "File › Web › Run", "Place", "Reload", "Reload"]);
}

/// A cap names a command once per scope even if it holds two equivalent bindings there.
#[trial]
fn a_key_names_a_command_with_equivalent_bindings_once_per_scope() {
    let run = CommandDef::new("script.run", "Run", Scope::app())
        .with_path(["File", "Scripts", "Run"].map(str::to_owned).to_vec())
        .with_default(Binding::parse("Cmd+J").expect("a chord"))
        .with_default(Binding::parse("Ctrl+J").expect("a chord"))
        .with_default(Binding::parse("Text: Cmd+J").expect("a chord"));
    let mut options = fixture::options();
    pane_like_an_app(&mut options);
    let mut rig = Rig::new(Keymap::new(vec![run], Scopes::new().with_context("Text"), Platform::Windows), options, None);
    rig.click("Ctrl");
    assert_eq!(rig.names_with(Role::BUTTON, "Ctrl+J:"), ["Ctrl+J: Run, Run (Text)"]);
}

/// A long menu path wraps beside the keys, with its last menu and command still visible.
#[trial]
fn holder_links_wrap_beside_the_keys() {
    let long_path = ["File", "Scripts", "Document Preparation", "Production Workflows", "Export Presets", "Print", "Run"];
    let short_path = ["File", "Web", "Run"];
    let long = long_path.join(" › ");
    let short = short_path.join(" › ");
    let run = |id: &str, path: &[&str]| {
        CommandDef::new(id, "Run", Scope::app())
            .with_default(Binding::parse("J").expect("a key"))
            .with_path(path.iter().map(|part| (*part).to_owned()).collect())
    };
    let catalog = vec![run("script.print", &long_path), run("script.web", &short_path)];
    let mut options = fixture::options();
    pane_like_an_app(&mut options);
    let mut rig = Rig::new(Keymap::new(catalog, Scopes::new(), Platform::Windows), options, None);
    rig.click(&format!("J: {long}, {short}"));

    let dialog = rig.fixture.by_role(Role::DIALOG).first().expect("the dialog").rect;
    let page_up = cap(&rig, "Page Up").rect;
    let link = rig.named(&long, Role::LINK).rect;
    let short_link = rig.named(&short, Role::LINK).rect;
    assert!(link.height() > short_link.height(), "the long link wraps: {link:?} against {short_link:?}");
    for (name, bounds) in [(&long, link), (&short, short_link)] {
        assert!(dialog.contains_rect(bounds), "{name} stays inside the dialog: {bounds:?} in {dialog:?}");
        assert!(bounds.left() >= page_up.right(), "{name} stays beside the keys: {bounds:?} beside {page_up:?}");
        let text =
            rig.fixture.texts().iter().find(|text| &text.text == name && bounds.contains(text.rect.center())).expect("the link text is painted");
        assert!(!text.elided && text.clip.contains_rect(text.rect), "{name} is fully visible: {text:?}");
    }
}

/// Keys are painted with a fill of their own, and the legend words stand on fills too.
#[trial]
fn keys_and_the_legend_are_filled() {
    let mut rig = Rig::tuned(Platform::Windows, pane_like_an_app);
    let q = cap(&rig, "Q").rect;
    let legend = rig.fixture.texts().iter().find(|text| text.text == "Application").expect("the legend word Application").rect;
    let fills = filled(&rig.fixture.frame_shapes());
    assert!(fills.iter().any(|(rect, _)| (rect.center() - q.center()).length() < 2.0 && rect.width() > 20.0), "the key Q has a fill: {q:?}");
    assert!(fills.iter().any(|(rect, _)| rect.contains_rect(legend)), "the legend word stands on a fill: {legend:?}");
}

/// The texts painted inside the M key, bound to the marquee tools: its letter's rect and the command's name.
fn m_key_texts(rig: &Rig) -> (egui::Rect, egui::Rect, egui::Rect, String) {
    let m = rig
        .fixture
        .by_role(Role::BUTTON)
        .into_iter()
        .find(|node| rig.fixture.tree().name_of(node.node).is_some_and(|name| name.starts_with("M:")))
        .expect("the M key, bound to the marquee tools")
        .rect;
    let texts = rig.fixture.texts();
    let inside: Vec<_> = texts.iter().filter(|text| m.contains(text.rect.center())).collect();
    let legend = inside.iter().find(|text| text.text == "M").expect("the key's letter").rect;
    let name = inside.iter().find(|text| text.text != "M").expect("the command's name on the key");
    (m, legend, name.rect, name.text.clone())
}

/// A keymap the app replaces while the dialog is open can bind a key by default that was free: the key shows its
/// command although the user's own shortcuts are the same.
#[trial]
fn a_new_default_shortcut_shows_on_its_key_at_once() {
    let mut rig = Rig::tuned(Platform::Windows, pane_like_an_app);
    let q = |rig: &Rig| rig.names_with(Role::BUTTON, "Q:");
    assert!(rig.has_role(Role::BUTTON, "Q") && q(&rig).is_empty(), "the key is free: {:?}", q(&rig));
    rig.replace_commands(|catalog| {
        let front = catalog.iter_mut().find(|def| def.command.id == "object.front").expect("Bring to Front");
        front.defaults = vec![Binding::parse("Q").expect("a key")];
    });
    assert!(q(&rig).iter().any(|name| name.contains("Bring to Front")), "the key names its command: {:?}", q(&rig));
}

/// By default a key's command name takes one line on the cap's upper half, cut short with an ellipsis, over the key's
/// letter.
#[trial]
fn a_long_command_name_is_one_line_over_its_key_by_default() {
    let rig = Rig::tuned(Platform::Windows, pane_like_an_app);
    let (m, legend, name, _) = m_key_texts(&rig);
    assert!(m.expand(0.5).contains_rect(name), "the name stays inside its key {m:?}: {name:?}");
    assert!(name.bottom() <= legend.top() + 0.5, "the name stands above the letter: {name:?} and {legend:?}");
    assert!(name.height() < 1.5 * legend.height(), "the name keeps to one line: {name:?}");
}

/// Under `CapNames::Wrapped` a key's command name too long for one line of its cap wraps onto the lines above the
/// key's letter instead of being cut to its first letters, and stays inside the cap.
#[trial]
fn a_long_command_name_wraps_inside_its_key() {
    let rig = Rig::tuned(Platform::Windows, |options| {
        pane_like_an_app(options);
        options.cap_names = craft_menu::shortcuts::CapNames::Wrapped;
    });
    // A bound key is named by its letter and its commands.
    let m = rig
        .fixture
        .by_role(Role::BUTTON)
        .into_iter()
        .find(|node| rig.fixture.tree().name_of(node.node).is_some_and(|name| name.starts_with("M:")))
        .expect("the M key, bound to the marquee tools")
        .rect;
    let texts = rig.fixture.texts();
    let inside: Vec<_> = texts.iter().filter(|text| m.contains(text.rect.center())).collect();
    let legend = inside.iter().find(|text| text.text == "M").expect("the key's letter").rect;
    let name = inside.iter().find(|text| text.text != "M").expect("the command's name on the key");
    assert!(m.expand(0.5).contains_rect(name.rect), "the name stays inside its key {m:?}: {:?}", name.rect);
    assert!(!name.rect.intersects(legend), "the name stands above the letter: {:?} and {legend:?}", name.rect);
    assert!(
        !name.text.contains('\u{2026}') || name.rect.height() > 1.5 * legend.height(),
        "a name cut short has used more than one line first: {:?} in {:?}",
        name.text,
        name.rect
    );
}

/// The set row's actions are framed buttons.
#[trial]
fn the_set_row_buttons_are_framed() {
    let mut rig = Rig::mac_with_sets(Profiles::default());
    let new = rig.find("New Set\u{2026}").rect;
    let shapes = rig.fixture.frame_shapes();
    let framed = shapes.iter().any(|shape| match shape {
        Shape::Rect(rect) => {
            let r = rect.visual_bounding_rect();
            (r.center() - new.center()).length() < 3.0 && r.width() >= new.width() - 3.0 && (rect.fill.a() > 0 || !rect.stroke.is_empty())
        }
        _ => false,
    });
    assert!(framed, "New Set\u{2026} is drawn as a framed button: {new:?}");
}

/// A shortcut is one keycap per key (`Ctrl`, `S`), the framework's look for a chord.
#[trial]
fn a_shortcut_is_one_keycap_per_key() {
    let rig = Rig::tuned(Platform::Windows, |_| {});
    let texts: Vec<&str> = rig.fixture.texts().iter().map(|text| text.text.as_str()).collect();
    assert!(texts.contains(&"Ctrl") && texts.contains(&"S"), "Save's shortcut shows a keycap for Ctrl and one for S: {texts:?}");
    assert!(!texts.contains(&"Ctrl+S"), "not one text for the chord: {texts:?}");
}

/// The add button stands right after the last text of its row's shortcut cell, whether the cell holds a chord or None.
#[trial]
fn the_add_button_follows_the_chips_of_every_row() {
    let rig = Rig::tuned(Platform::Windows, |_| {});
    let adds: Vec<Target> = rig
        .fixture
        .by_role(Role::BUTTON)
        .into_iter()
        .filter(|node| rig.fixture.tree().name_of(node.node).is_some_and(|name| name.starts_with("Add a shortcut to")))
        .collect();
    assert!(adds.len() >= 3, "rows with an add button: {}", adds.len());
    for add in adds {
        let before = rig
            .fixture
            .texts()
            .iter()
            .filter(|text| (text.rect.center().y - add.rect.center().y).abs() < 6.0 && text.rect.right() <= add.rect.left() + 1.0)
            .map(|text| text.rect.right())
            .fold(f32::MIN, f32::max);
        assert!(add.rect.left() - before < 24.0, "the add button {:?} follows its chips ({before})", add.rect);
    }
}

/// Across the dialog, the keys take its whole width and the clicked key's shortcuts stand under them, beside the
/// commands, instead of sharing the keys' row.
#[trial]
fn across_the_dialog_the_keys_take_the_width_and_the_key_list_stands_beside_the_commands() {
    let placed = |place: KeyboardPlace| {
        move |options: &mut craft_menu::shortcuts::Options| {
            pane_like_an_app(options);
            options.keyboard_place = place;
        }
    };
    let above = Rig::tuned(Platform::Windows, placed(KeyboardPlace::Above));
    let mut across = Rig::tuned(Platform::Windows, placed(KeyboardPlace::Across));
    let (q_above, q_across) = (cap(&above, "Q").rect, cap(&across, "Q").rect);
    assert!(q_across.width() > q_above.width(), "the keys get the key list's share too: {q_across:?} against {q_above:?}");
    across.click("Q");
    let dialog = across.fixture.by_role(Role::DIALOG).first().expect("the dialog").rect;
    let space = cap(&across, "Space").rect;
    let heading = across.fixture.texts().iter().find(|text| text.text == "Key: Q").expect("the clicked key's list").rect;
    assert!(heading.top() > space.bottom(), "the key list stands under the keys: {heading:?} under {space:?}");
    assert!(heading.left() > dialog.center().x, "the key list stands beside the commands, at the right: {heading:?} in {dialog:?}");
}

/// In two tones a panel key takes a fill apart from an application key's, the legend names two fills and no third
/// word for keys held both ways, and a free key keeps its own fill.
#[trial]
fn two_tones_fill_panel_keys_apart_and_the_legend_drops_both() {
    let rig = |fill: CapFill| {
        Rig::tuned(Platform::Windows, |options| {
            pane_like_an_app(options);
            options.cap_fill = fill;
        })
    };
    let fill_at = |rig: &mut Rig, rect: egui::Rect| {
        filled(&rig.fixture.frame_shapes())
            .into_iter()
            .rev()
            .find(|(shape, _)| shape.contains(rect.center()) && shape.width() <= rect.width() + 8.0)
            .map(|(_, color)| color)
    };
    let described = |rig: &Rig, description: &str| {
        let tree = rig.fixture.tree();
        rig.fixture
            .by_role(Role::BUTTON)
            .into_iter()
            .find(|node| tree.description_of(node.node) == Some(description))
            .unwrap_or_else(|| panic!("a key described {description:?}"))
            .rect
    };
    let mut solid = rig(CapFill::Solid);
    let mut two = rig(CapFill::TwoTone);
    let (app, panel) = (described(&two, "Application"), described(&two, "Panel or context"));
    let (two_app, two_panel) = (fill_at(&mut two, app), fill_at(&mut two, panel));
    assert!(two_app.is_some() && two_panel.is_some(), "held keys are painted");
    assert_ne!(two_app, two_panel, "a panel key stands apart from an application key");
    let free = cap(&two, "Q").rect;
    assert_eq!(fill_at(&mut two, free), fill_at(&mut solid, free), "a free key keeps its own fill");
    assert!(solid.fixture.texts().iter().any(|text| text.text == "Both"), "solid fills name keys held both ways");
    assert!(!two.fixture.texts().iter().any(|text| text.text == "Both"), "two tones show both ways on the key instead");
}

/// Across the dialog the keyboard is full size: its numeric keypad's keys are named apart from the main block's.
#[trial]
fn across_the_dialog_the_keyboard_has_a_numeric_keypad() {
    let rig = Rig::tuned(Platform::Windows, |options| {
        pane_like_an_app(options);
        options.keyboard_place = KeyboardPlace::Across;
    });
    let tree = rig.fixture.tree();
    let names: Vec<String> = rig.fixture.by_role(Role::BUTTON).into_iter().filter_map(|node| tree.name_of(node.node).map(str::to_owned)).collect();
    let seven = cap(&rig, "7").rect;
    let pad = rig
        .fixture
        .by_role(Role::BUTTON)
        .into_iter()
        .find(|node| tree.name_of(node.node).is_some_and(|name| name.starts_with("Keypad 7")))
        .unwrap_or_else(|| panic!("a keypad 7 among {names:?}"))
        .rect;
    assert!(pad.left() > seven.right() && pad.top() > seven.top(), "the keypad stands right of the main block, its 7 below the digit row");
}
