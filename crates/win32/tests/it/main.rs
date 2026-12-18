//! Exercise the same enumeration protocol on every platform, with injected system results.
#[path = "../../src/keyboard/snapshot.rs"]
mod snapshot;

#[test]
fn keyboard_layout_enumeration_rejects_count_failure() {
    let mut calls = 0;
    let count_failure = snapshot::read::<usize>(
        |_| {
            calls += 1;
            0
        },
        || panic!("a failed enumeration must not become a snapshot of only the current layout"),
    );
    assert!(count_failure.is_err());
    assert_eq!(calls, 1);
}

#[test]
fn keyboard_layout_enumeration_rejects_fill_failure() {
    let fill_failure = snapshot::read::<usize>(
        |buffer| if buffer.is_none() { 2 } else { 0 },
        || panic!("a failed enumeration must not become a snapshot of only the current layout"),
    );
    assert!(fill_failure.is_err());
}

#[test]
fn keyboard_layout_enumeration_refuses_a_potentially_truncated_snapshot() {
    let grew = snapshot::read::<usize>(
        |buffer| match buffer {
            None => 1,
            Some(buffer) => {
                buffer.copy_from_slice(&[7, 9]);
                2
            }
        },
        || Some(7),
    );
    assert!(grew.is_err());

    let stable = snapshot::read(
        |buffer| match buffer {
            None => 2,
            Some(buffer) => {
                buffer[..2].copy_from_slice(&[7, 9]);
                2
            }
        },
        || Some(7),
    )
    .expect("the buffer has room for both layouts");
    assert_eq!(stable, [7, 9]);
}

#[test]
fn keyboard_layout_snapshot_uses_only_filled_handles_and_includes_current_once() {
    for (current, expected) in [(Some(7), vec![7]), (Some(9), vec![7, 9]), (None, vec![7])] {
        let handles = snapshot::read(
            |buffer| match buffer {
                None => 2,
                Some(buffer) => {
                    buffer[0] = 7;
                    1
                }
            },
            || current,
        )
        .expect("enumeration succeeded");
        assert_eq!(handles, expected);
    }
}

#[cfg(windows)]
#[test]
fn share_file_refuses_a_missing_window_or_file_without_calling_com() {
    use craft_win32::share::share_file;

    let file = std::env::temp_dir().join("craft-win32-share-test.pdf");
    assert!(share_file(0, &file).is_err());
    let _ = std::fs::remove_file(&file);
    assert!(share_file(1, &file).is_err());
}
