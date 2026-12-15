//! An open menu in a pass with no measuring run, where each row registers with its level as the row runs: the letter
//! each row announces, and how often a row's shortcut is measured.

use craft_host::target::Os;
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::testing::{Fixture, last_pass_measure_asks, last_pass_measuring_runs, trial};

/// A row takes the letter it has among all its siblings, not among the rows before it: "Save" leaves S to the later
/// "&Select All" and takes A, in every frame the open menu runs.
#[trial]
fn a_row_announces_the_letter_it_has_among_all_its_siblings() {
    let mut fixture = Fixture::new(|ui| {
        let mut open = true;
        let _ = Menu::new("File").open(Bind::bound(&mut open)).id_salt("menu").show(ui, |ui, _| {
            MenuItem::new("Save").show(ui);
            MenuItem::new("&Select All").show(ui);
        });
    });
    // A Mac menu has no access letters.
    fixture.os(Os::Linux).settle();
    for frame in 0..3 {
        let key = |fixture: &Fixture, label: &str| {
            let row = fixture.by_label(label).expect("the menu shows the row");
            fixture.tree().access_key_of(row.node)
        };
        assert!(last_pass_measuring_runs(fixture.ctx()).is_empty(), "frame {frame}: the settled menu runs no measuring run");
        assert_eq!(key(&fixture, "Save"), Some('A'), "frame {frame}: Save leaves S to Select All");
        assert_eq!(key(&fixture, "Select All"), Some('S'), "frame {frame}: Select All keeps its marked letter");
        fixture.frame(vec![]);
    }
}

/// Each row of an open menu measures its shortcut once in a pass, though its measure and parts ask for the width
/// several times.
#[trial]
fn an_open_menu_measures_each_shortcut_once_a_pass() {
    const ROWS: u32 = 20;
    let mut fixture = Fixture::new(|ui| {
        let mut open = true;
        let _ = Menu::new("Items").open(Bind::bound(&mut open)).id_salt("menu").show(ui, |ui, _| {
            for key in 0..ROWS {
                MenuItem::new(format!("Item {key}")).shortcut(format!("Ctrl+{key}")).id_salt(key).show(ui);
            }
        });
    });
    fixture.settle().idle(2);
    let asks = last_pass_measure_asks(fixture.ctx());
    let of = |name: &str| asks.iter().filter(|(ty, _)| ty.ends_with(name)).map(|(_, count)| *count).sum::<u32>();
    assert!(of("::MenuItem<'_>") > ROWS, "the rows are asked to measure more than once each: {asks:?}");
    assert_eq!(of("::Kbd"), ROWS, "each row measures its shortcut once: {asks:?}");
}
