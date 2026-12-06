//! Window › Arrange: which n-up entries are enabled.

use craft_behavior::dock::Arrangement;

const TWO_AND_THREE_UP: [Arrangement; 5] = [
    Arrangement::TwoUpVertical,
    Arrangement::TwoUpHorizontal,
    Arrangement::ThreeUpVertical,
    Arrangement::ThreeUpHorizontal,
    Arrangement::ThreeUpStacked,
];

/// 4-up and 6-up count document windows: 4-up comes on with the fourth window and 6-up only with the sixth, so with
/// four and five windows 4-up is enabled while 6-up stays greyed.
#[test]
fn four_up_and_six_up_wait_for_enough_document_windows() {
    for windows in 0..=8 {
        let documents = windows.min(3);
        let four = Arrangement::FourUp.enabled_with_windows(documents, windows, 1, 0);
        let six = Arrangement::SixUp.enabled_with_windows(documents, windows, 1, 0);
        assert_eq!(four, windows >= 4, "4-up with {documents} documents in {windows} windows");
        assert_eq!(six, windows >= 6, "6-up with {documents} documents in {windows} windows");
    }
}

/// A second window of a document counts as a document window: three documents plus a second window of one of them
/// enable 4-up, where the three documents alone do not.
#[test]
fn a_second_window_of_a_document_counts_toward_four_up() {
    assert!(!Arrangement::FourUp.enabled_with_windows(3, 3, 1, 0), "three documents in three windows grey 4-up");
    assert!(Arrangement::FourUp.enabled_with_windows(3, 4, 1, 1), "a second window of one of them enables 4-up");
    assert!(!Arrangement::SixUp.enabled_with_windows(3, 4, 1, 1), "6-up stays greyed with four document windows");
}

/// 2-up and 3-up keep counting documents: more windows of one document do not change them.
#[test]
fn two_up_and_three_up_keep_counting_documents() {
    for arrangement in TWO_AND_THREE_UP {
        assert_eq!(
            arrangement.enabled_with_windows(1, 4, 1, 3),
            arrangement.enabled(1, 1, 3),
            "{arrangement:?}: extra windows of one document change nothing"
        );
    }
}

/// Without a window count each document is one window: four and five documents enable 4-up only, six both.
#[test]
fn one_window_per_document_without_a_window_count() {
    for documents in [4, 5] {
        assert!(Arrangement::FourUp.enabled(documents, 1, 0), "4-up with {documents} documents");
        assert!(!Arrangement::SixUp.enabled(documents, 1, 0), "6-up greyed with {documents} documents");
    }
    assert!(Arrangement::SixUp.enabled(6, 1, 0), "6-up with six documents");
}
