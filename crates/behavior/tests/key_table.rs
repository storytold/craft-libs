//! The key table's collection rows.

use craft_behavior::Intent;
use craft_behavior::keys::{KeyRole, intent};
use craft_host::target::Os;
use craft_keymap::{Key, Mods};

/// On every platform F2 renames the lead of a renamable collection and Enter is left to activation.
#[test]
fn f2_renames_and_enter_activates_on_every_platform() {
    let role = KeyRole::new().rename(true).space(true).moves(true);
    for os in [Os::Mac, Os::Windows, Os::Linux] {
        assert_eq!(intent(os, Key::F2, Mods::NONE, role), Some(Intent::Rename), "{os:?}: F2 renames");
        assert_eq!(intent(os, Key::Enter, Mods::NONE, role), None, "{os:?}: Enter is activation, not rename");
        assert_ne!(intent(os, Key::Down, Mods::CMD, role), Some(Intent::Activate), "{os:?}: Cmd+Down does not activate");
    }
}

/// Ctrl+Space (Control on macOS) toggles the lead's pick only where several items can be picked; elsewhere it is the
/// app's.
#[test]
fn ctrl_space_toggles_the_pick_only_in_a_multi_select_collection() {
    let single = KeyRole::new().space(true).moves(true);
    let multi = single.multi_select(true);
    for (os, mods) in [(Os::Mac, Mods::CTRL), (Os::Windows, Mods::CMD), (Os::Linux, Mods::CMD)] {
        assert_eq!(intent(os, Key::Space, mods, multi), Some(Intent::TogglePick), "{os:?}: multi-select");
        assert_eq!(intent(os, Key::Space, mods, single), None, "{os:?}: single-select");
    }
    assert_eq!(intent(Os::Mac, Key::Space, Mods::CMD, multi), None, "Cmd+Space stays the system's on macOS");
}

/// Shift with Left or Right is no move in rows stacked one per line, so the app's keys get it; a grid, and stacked rows
/// whose arrows move a cursor of their own (a track stack's time cursor), keep it as an extending move.
#[test]
fn shift_left_and_right_are_no_moves_in_stacked_rows() {
    let grid = KeyRole::new().space(true).moves(true);
    let stacked = grid.stacked(true);
    let cursor = stacked.cursor_arrows(true);
    for os in [Os::Mac, Os::Windows] {
        for key in [Key::Left, Key::Right] {
            assert_eq!(intent(os, key, Mods::SHIFT, stacked), None, "{os:?} {key:?}: stacked rows");
            assert!(matches!(intent(os, key, Mods::SHIFT, grid), Some(Intent::Move(_, mods)) if mods.extend), "{os:?} {key:?}: a grid extends");
            let word = Mods { shift: true, ..Mods::CMD };
            assert!(matches!(intent(os, key, word, cursor), Some(Intent::Move(_, mods)) if mods.extend), "{os:?} {key:?}: a cursor extends");
            assert!(matches!(intent(os, key, Mods::NONE, stacked), Some(Intent::Move(..))), "{os:?} {key:?}: plain arrows still move");
        }
    }
}

/// Alt+Down and Alt+Up open and close nothing in rows whose arrows are the owner's or move a cursor of their own (a track
/// stack, whose host nudges its clips with Alt+arrow); elsewhere they open and close.
#[test]
fn alt_up_and_down_are_the_apps_in_rows_without_lead_arrows() {
    let rows = KeyRole::new().space(true).moves(true);
    for os in [Os::Mac, Os::Windows] {
        for (key, opens) in [(Key::Down, Intent::Open), (Key::Up, Intent::Close)] {
            assert_eq!(intent(os, key, Mods::ALT, rows), Some(opens), "{os:?} {key:?}: plain rows");
            for role in [rows.owner_arrows(true), rows.cursor_arrows(true)] {
                assert_eq!(intent(os, key, Mods::ALT, role), None, "{os:?} {key:?}: the app's");
            }
        }
    }
}

/// L-160c: Alt with Up or Down opens or closes nothing on rows stacked one per line, so the app's keys get it (a layer
/// stack's Move Up and Move Down); an opener keeps Alt+Down to open and Alt+Up to close, and plain Left still moves
/// back on the rows (a tree row's close).
#[test]
fn alt_up_and_down_open_and_close_nothing_on_stacked_rows() {
    let stacked = KeyRole::new().space(true).moves(true).stacked(true);
    let opener = KeyRole::new();
    for os in [Os::Mac, Os::Windows, Os::Linux] {
        assert_eq!(intent(os, Key::Up, Mods::ALT, stacked), None, "{os:?}: Alt+Up on stacked rows");
        assert_eq!(intent(os, Key::Down, Mods::ALT, stacked), None, "{os:?}: Alt+Down on stacked rows");
        assert_eq!(intent(os, Key::Down, Mods::ALT, opener), Some(Intent::Open), "{os:?}: an opener's Alt+Down");
        assert_eq!(intent(os, Key::Up, Mods::ALT, opener), Some(Intent::Close), "{os:?}: an opener's Alt+Up");
        assert!(matches!(intent(os, Key::Left, Mods::NONE, stacked), Some(Intent::Move(..))), "{os:?}: Left still moves back");
    }
}

/// Off macOS Ctrl+Page Up and Page Down switch the pages of a tab strip; on a document canvas Cmd or Ctrl turns the
/// page moves sideways on every platform.
#[test]
fn cmd_or_ctrl_page_keys_scroll_a_document_sideways_and_switch_a_tab_strips_pages() {
    let document = KeyRole::new().nudge(true).document(true);
    for os in [Os::Mac, Os::Windows, Os::Linux] {
        let lead = matches!(intent(os, Key::PageDown, Mods::CMD, document), Some(Intent::Move(craft_behavior::NavMove::PageDown, mods)) if mods.lead);
        assert!(lead, "{os:?}: a page move with lead on a document");
    }
    let tabs = KeyRole::new().pages(true);
    assert_eq!(intent(Os::Windows, Key::PageDown, Mods::CMD, tabs), Some(Intent::switch_page(true)), "a tab strip's Ctrl+Page Down");
    assert_eq!(intent(Os::Windows, Key::PageUp, Mods::CMD, tabs), Some(Intent::switch_page(false)), "a tab strip's Ctrl+Page Up");
}

/// The platform's page-switch chords belong to a collection of pages only. On a canvas, a list or a button nothing
/// switches pages, so the app's shortcut on the same chord gets the press (Bring to Front on Cmd+Shift+]).
#[test]
fn page_switch_chords_are_the_apps_outside_a_collection_of_pages() {
    let all_the_way = Mods { shift: true, ..Mods::CMD };
    // Shift types the curly brackets on a US layout; a menu's key equivalent reports the plain ones.
    let chords = [
        (Os::Mac, Key::CloseBracket, all_the_way, true),
        (Os::Mac, Key::CloseCurlyBracket, all_the_way, true),
        (Os::Mac, Key::OpenBracket, all_the_way, false),
        (Os::Mac, Key::OpenCurlyBracket, all_the_way, false),
        (Os::Windows, Key::PageDown, Mods::CMD, true),
        (Os::Linux, Key::PageUp, Mods::CMD, false),
    ];
    for (os, key, mods, forward) in chords {
        assert_eq!(intent(os, key, mods, KeyRole::new().pages(true)), Some(Intent::switch_page(forward)), "{os:?} {key:?}: a tab strip");
        assert_eq!(intent(os, key, mods, KeyRole::new()), None, "{os:?} {key:?}: a button");
        assert_eq!(intent(os, key, mods, KeyRole::new().space(true).moves(true)), None, "{os:?} {key:?}: a list");
    }
    let canvas = KeyRole::new().nudge(true).document(true);
    for key in [Key::CloseBracket, Key::CloseCurlyBracket, Key::OpenBracket, Key::OpenCurlyBracket] {
        assert_eq!(intent(Os::Mac, key, all_the_way, canvas), None, "{key:?}: a document canvas");
    }
}

/// A use of the same chord that a role declares comes before the page switch: the stacking keys of a reorderable tab
/// strip, and the sideways page move of a collection of pages on a document canvas.
#[test]
fn a_stacking_reorder_and_a_documents_page_move_come_before_the_page_switch() {
    use craft_behavior::{NavMove, ReorderKeys};
    let tabs = KeyRole::new().pages(true);
    let stacking = tabs.reorderable(Some(ReorderKeys::Stacking));
    let all_the_way = Mods { shift: true, ..Mods::CMD };
    assert_eq!(intent(Os::Mac, Key::CloseBracket, all_the_way, stacking), Some(Intent::move_item(true, true)));
    let on_document = intent(Os::Windows, Key::PageDown, Mods::CMD, tabs.document(true));
    assert!(matches!(on_document, Some(Intent::Move(NavMove::PageDown, mods)) if mods.lead), "{on_document:?}");
}

/// Cmd+Home and Cmd+End (Ctrl off macOS) are Start and End moves with lead on a document canvas on every platform;
/// with Alt they are not moves there. Elsewhere on macOS Cmd+Home and Cmd+End are not moves.
#[test]
fn cmd_or_ctrl_home_and_end_lead_on_a_document_canvas() {
    use craft_behavior::{Granularity, MoveMods, NavMove};
    let document = KeyRole::new().nudge(true).document(true);
    let keys = [(Key::Home, NavMove::Start), (Key::End, NavMove::End)];
    for os in [Os::Mac, Os::Windows, Os::Linux] {
        for (key, step) in keys {
            for (mods, extend) in [(Mods::CMD, false), (Mods { shift: true, ..Mods::CMD }, true)] {
                let lead = Intent::Move(step, MoveMods::new(extend, true, Granularity::Document));
                assert_eq!(intent(os, key, mods, document), Some(lead), "{os:?} {key:?} {mods:?}: a move with lead on a document");
            }
            for mods in [Mods::ALT, Mods { alt: true, ..Mods::CMD }] {
                assert_eq!(intent(os, key, mods, document), None, "{os:?} {key:?} {mods:?}: Alt leaves the key to the app");
            }
        }
    }
    for (role, place) in [(KeyRole::new(), "off a canvas"), (KeyRole::new().text(true).document(true), "in a text field on a canvas")] {
        for (key, step) in keys {
            assert_eq!(intent(Os::Mac, key, Mods::CMD, role), None, "Cmd+{key:?} {place} on macOS");
            let whole = Intent::Move(step, MoveMods::new(false, true, Granularity::Document));
            assert_eq!(intent(Os::Windows, key, Mods::CMD, role), Some(whole), "Ctrl+{key:?} {place}");
            let line = Intent::Move(step, MoveMods::new(false, false, Granularity::Line));
            for mods in [Mods::NONE, Mods::ALT] {
                assert_eq!(intent(Os::Mac, key, mods, role), Some(line.clone()), "{mods:?} {key:?} {place}");
            }
        }
    }
}
