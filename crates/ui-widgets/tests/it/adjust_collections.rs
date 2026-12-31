//! `Adjust` on the parts of collections, menus, tabs and display components: a look set alone gets its room, and what
//! lined up still lines up.

use craft_behavior::{ColumnKey, ColumnWidth, IconId, keyed};
use craft_theme::TypeRole;
use craft_ui::contract::{Bind, ColumnSpec, Show as _, ShowCollection as _, ShowContainer as _};
use craft_ui::display::{Badge, BadgeStyle, StatusCard, StatusCardStyle};
use craft_ui::layout_components::Stack;
use craft_ui::list::{FindingsSummary, FindingsSummaryStyle, ListRow, ListRowStyle};
use craft_ui::menu::{Menu, MenuFieldRow, MenuItem, MenuItemStyle};
use craft_ui::runtime::env::{Overrides, with_env};
use craft_ui::style::Adjust;
use craft_ui::table::Table;
use craft_ui::tabs::{Tab, TabKind, TabStyle};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::TextField;
use egui::{Rect, Ui, Vec2};
use std::cell::Cell;
use std::rc::Rc;

static DOT: Adjust<FindingsSummaryStyle> = Adjust::new("test.dot", |style, _| style.good.side += 20.0);
static SUMMARY_TEXT: Adjust<FindingsSummaryStyle> = Adjust::new("test.summary-text", |style, _| style.text.role = TypeRole::Display);
static CARD_TEXT: Adjust<StatusCardStyle> = Adjust::new("test.card-text", |style, _| style.text.role = TypeRole::Display);
static MUTED_TEXT: Adjust<BadgeStyle> = Adjust::new("test.muted-text", |style, _| style.muted.role = TypeRole::Display);
static TAB_ICON: Adjust<TabStyle> = Adjust::new("test.tab-icon", |style, _| style.icon.side += 20.0);
static TAB_LABEL: Adjust<TabStyle> = Adjust::new("test.tab-label", |style, _| style.label.role = TypeRole::Display);
static MENU_ICON: Adjust<MenuItemStyle> = Adjust::new("test.menu-icon", |style, _| style.icon.side += 20.0);
static MENU_INSET: Adjust<MenuItemStyle> = Adjust::new("test.menu-inset", |style, _| style.metrics.padding.start += 30.0);
static ROW_LABEL: Adjust<ListRowStyle> = Adjust::new("test.row-label", |style, _| style.text.role = TypeRole::Display);
static ROW_SLOT: Adjust<ListRowStyle> = Adjust::new("test.row-slot", |style, _| style.sizes.icon += 20.0);

/// A component, the change of one field of its style, and the extent that has to grow with it.
#[derive(Clone, Copy)]
struct Case {
    name: &'static str,
    show: fn(&mut Ui) -> Vec2,
    adjust: fn(&mut Overrides),
    extent: fn(Vec2) -> f32,
}

const CASES: [Case; 8] = [
    Case { name: "the summary's dot", show: summary, adjust: |scope| _ = scope.adjust(&DOT), extent: |size| size.x },
    Case { name: "the summary's text", show: summary, adjust: |scope| _ = scope.adjust(&SUMMARY_TEXT), extent: |size| size.x },
    Case {
        name: "a status card's text",
        show: |ui| StatusCard::new("Saved").show(ui).rect.size(),
        adjust: |scope| _ = scope.adjust(&CARD_TEXT),
        extent: |size| size.x,
    },
    Case {
        name: "a muted badge's label",
        show: |ui| Badge::new("Draft").muted().show(ui).rect.size(),
        adjust: |scope| _ = scope.adjust(&MUTED_TEXT),
        extent: |size| size.x,
    },
    Case {
        name: "a tab's icon",
        show: |ui| Tab::new("Map").icon(IconId::new("eye")).show(ui).response.rect.size(),
        adjust: |scope| _ = scope.adjust(&TAB_ICON),
        extent: |size| size.x,
    },
    Case {
        name: "a text tab's label",
        show: |ui| Tab::new("Map").kind(TabKind::Text).show(ui).response.rect.size(),
        adjust: |scope| _ = scope.adjust(&TAB_LABEL),
        extent: |size| size.y,
    },
    Case {
        name: "a menu row's icon",
        show: |ui| MenuItem::new("Copy").icon(IconId::new("eye")).show(ui).response.rect.size(),
        adjust: |scope| _ = scope.adjust(&MENU_ICON),
        extent: |size| size.y,
    },
    Case {
        name: "a list row's label over its detail",
        show: |ui| ListRow::new("Export").detail("40 %").show(ui).response.rect.size(),
        adjust: |scope| _ = scope.adjust(&ROW_LABEL),
        extent: |size| size.y,
    },
];

fn summary(ui: &mut Ui) -> Vec2 {
    FindingsSummary::new(&[]).show(ui).rect.size()
}

#[trial]
fn a_look_set_alone_gets_its_room() {
    for case in CASES {
        let seen = Rc::new(Cell::new([Vec2::ZERO; 2]));
        let out = seen.clone();
        let mut fixture = Fixture::new(move |ui| {
            Stack::new().show(ui, |ui, _| {
                let plain = (case.show)(ui);
                seen.set([plain, with_env(ui, case.adjust, case.show)]);
            });
        });
        fixture.room(egui::vec2(600.0, 400.0)).settle();
        let [plain, adjusted] = out.get().map(case.extent);
        assert!(adjusted > plain + 1.0, "{}: {adjusted} against {plain}", case.name);
    }
}

const NAME: ColumnKey = ColumnKey::new("name");

/// A table with a chip column, a menu whose field row stands under a plain one, and a row with a detail line.
fn lined_up(ui: &mut Ui) {
    Stack::new().show(ui, |ui, _| {
        let keys = [0_usize];
        let columns = vec![ColumnSpec::new(NAME, "Name", ColumnWidth::fill(1.0))];
        let _ = Table::new("Files", columns).label_chip_column(NAME).max_rows(1).show_items(ui, &keyed(&keys, |key: &usize| *key), &mut |_, icx| {
            ListRow::new("Footage").cells(icx.cells()).label_chip(craft_theme::Srgba::rgb(0.5, 0.3, 0.8), "Violet")
        });
        Menu::inline("Rows").show(ui, |ui, _| {
            MenuItem::new("Copy").show(ui);
            MenuFieldRow::new("Suffix", TextField::new("File suffix", Bind::given(String::new())), |_| {}).show(ui);
        });
        ListRow::new("Export").detail("40 %").show(ui);
    });
}

#[trial]
fn what_lined_up_still_lines_up_under_an_adjustment() {
    let painted = |adjusted: bool| {
        let mut fixture = Fixture::new(move |ui| {
            let change = |scope: &mut Overrides| {
                if adjusted {
                    scope.adjust(&ROW_SLOT).adjust(&ROW_LABEL).adjust(&MENU_INSET);
                }
            };
            with_env(ui, change, lined_up);
        });
        fixture.room(egui::vec2(600.0, 600.0)).settle();
        ["Name", "Footage", "Copy", "Suffix", "Export", "40 %"].map(|text| -> Rect {
            fixture.texts().iter().find(|painted| painted.text == text).map(|painted| painted.rect).unwrap_or_else(|| panic!("{text} is painted"))
        })
    };
    let (shared, adjusted) = (painted(false), painted(true));
    let [header, label, item, field] = [0, 1, 2, 3].map(|at| adjusted[at].left() - shared[at].left());
    assert!(label > 10.0 && (header - label).abs() < 0.5, "the header moves with the labels past the wider chips: {header} against {label}");
    assert!(item > 10.0 && (field - item).abs() < 0.5, "a field row's label moves with the other rows': {field} against {item}");
    let [.., name, detail] = adjusted;
    assert!(detail.top() >= name.bottom() - 0.5, "the detail stands under the taller label: {detail:?} against {name:?}");
}
