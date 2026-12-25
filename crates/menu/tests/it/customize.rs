//! Edit › Menus on submenus (photocraft#14338): a hidden submenu leaves the menus with everything in it, and a
//! coloured submenu shades its own row in the in-window bar, not the rows inside it.

use craft_host::target::Os;
use craft_menu::{CommandRef, Customization, LayoutOptions, MenuBarUi, Node, Row, Target, from_items, layout};
use craft_theme::Srgba;
use craft_ui::contract::Tracked;
use craft_ui::testing::{Fixture, trial};

const BLUE: Srgba = Srgba::rgb(0.2, 0.4, 0.8);

fn rows() -> Vec<Row> {
    vec![
        Row::new(&["Edit"], CommandRef::new("edit.copy"), "Copy"),
        Row::new(&["Edit", "Paste Special"], CommandRef::new("edit.pasteInPlace"), "Paste in Place"),
        Row::new(&["Edit", "Paste Special"], CommandRef::new("edit.pasteInto"), "Paste Into"),
        Row::new(&["Edit", "Paste Special", "More"], CommandRef::new("edit.pasteDeep"), "Deep"),
        Row::new(&["Edit", "Fill"], CommandRef::new("edit.fill"), "Fill Content"),
        Row::new(&["Edit"], CommandRef::new("edit.clear"), "Clear"),
    ]
}

fn path(p: &[&str]) -> Vec<String> {
    p.iter().map(|s| (*s).to_owned()).collect()
}

fn submenu<'a>(nodes: &'a [Node], name: &str) -> Option<&'a Node> {
    nodes.iter().find(|n| matches!(n, Node::Submenu { label, .. } if label == name))
}

fn tint_of(node: Option<&Node>) -> Option<Srgba> {
    match node {
        Some(Node::Submenu { tint, .. }) => *tint,
        Some(Node::Item(item)) => item.tint,
        _ => None,
    }
}

#[trial]
fn a_hidden_submenu_leaves_the_menus_with_everything_in_it() {
    let mut rows = rows();
    Customization::new([], []).with_submenus([path(&["Edit", "Paste Special"])], []).apply(&mut rows);
    let bar = from_items(&["Edit"], &rows);
    let edit = &bar.menus[0].children;
    assert!(submenu(edit, "Paste Special").is_none(), "the submenu is gone: {edit:?}");
    assert!(rows.iter().all(|r| !r.path.starts_with(&path(&["Edit", "Paste Special"]))), "and the rows of its own submenus too");
    assert!(submenu(edit, "Fill").is_some(), "a sibling submenu stays");
    assert_eq!(rows.iter().filter(|r| r.path == ["Edit"]).count(), 2, "the menu's own items stay");
    // A path of one title names a top-level menu, which is never hidden.
    let mut rows = self::rows();
    Customization::new([], []).with_submenus([path(&["Edit"])], []).apply(&mut rows);
    assert_eq!(rows.len(), self::rows().len());
}

#[trial]
fn a_coloured_submenu_tints_its_own_row_only_through_the_layout() {
    let mut rows = rows();
    let custom = Customization::new([], []).with_submenus([], [(path(&["Edit", "Paste Special"]), BLUE)]);
    custom.apply(&mut rows);
    let mut bar = from_items(&["Edit"], &rows);
    custom.tint_submenus(&mut bar);
    let laid = layout(&bar, Target::Windows, &LayoutOptions::new("App")).bar;
    let edit = &laid.menus.iter().find(|m| m.title == "Edit").expect("Edit").children;
    let special = submenu(edit, "Paste Special");
    assert_eq!(tint_of(special), Some(BLUE), "the submenu's row keeps its colour through the layout");
    let Some(Node::Submenu { children, .. }) = special else { panic!("Paste Special") };
    assert!(children.iter().all(|n| tint_of(Some(n)).is_none()), "the rows inside are not tinted: {children:?}");
    assert!(tint_of(submenu(edit, "Fill")).is_none(), "nor a sibling submenu");
}

/// The fills painted under the row named `label` once the Edit menu is open (and `open` too, when given).
fn fills_under(colour: Option<Srgba>, label: &str, open: Option<&str>) -> Vec<egui::Color32> {
    let mut rows = rows();
    let custom = Customization::new([], []).with_submenus([], colour.map(|c| (path(&["Edit", "Paste Special"]), c)));
    custom.apply(&mut rows);
    let mut model = from_items(&["Edit"], &rows);
    custom.tint_submenus(&mut model);
    let bar = Tracked::new(model);
    let mut fixture = Fixture::new(move |ui| {
        MenuBarUi::new(&bar).show(ui);
    });
    fixture.os(Os::Linux).settle();
    let edit = fixture.by_label("Edit").expect("Edit title");
    fixture.click(&edit).settle();
    if let Some(open) = open {
        let head = fixture.by_label(open).expect("submenu row");
        fixture.click(&head).settle();
    }
    let row = fixture.by_label(label).expect("the row").rect;
    fixture
        .frame_shapes()
        .into_iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(r) if r.rect.contains(row.center()) && r.fill.a() > 0 => Some(r.fill),
            _ => None,
        })
        .collect()
}

#[trial]
fn the_bar_shades_a_coloured_submenus_row_and_not_its_items() {
    let plain = fills_under(None, "Paste Special", None);
    let tinted = fills_under(Some(BLUE), "Paste Special", None);
    assert_ne!(plain, tinted, "the coloured submenu's row is shaded");
    let plain_child = fills_under(None, "Paste Into", Some("Paste Special"));
    let tinted_child = fills_under(Some(BLUE), "Paste Into", Some("Paste Special"));
    assert_eq!(plain_child, tinted_child, "a row inside it is not");
}
