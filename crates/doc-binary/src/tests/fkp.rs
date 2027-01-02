//! Character formatting runs (`ChpxFkp`, [MS-DOC] 2.9.34), built by hand.

use crate::fkp::Bins;

#[test]
fn text_past_the_end_of_the_last_run_has_no_formatting_of_its_own() {
    // A page of the WordDocument stream (the second 512 bytes) with one run over FCs 100 to 110
    // whose Chpx is `sprmCFBold` on; the bin table says that page serves FCs 0 to 5000.
    let bold = [0x35, 0x08, 0x01];
    let mut word = vec![0u8; 1024];
    let page = &mut word[512..];
    page[..4].copy_from_slice(&100u32.to_le_bytes());
    page[4..8].copy_from_slice(&110u32.to_le_bytes());
    page[8] = 10; // rgb[0]: the Chpx is at byte 20 of the page
    page[20] = bold.len() as u8;
    page[21..21 + bold.len()].copy_from_slice(&bold);
    page[511] = 1; // crun
    let mut plc = Vec::new();
    for fc in [0u32, 5000, 1] {
        plc.extend_from_slice(&fc.to_le_bytes());
    }
    let bins = Bins::parse(&plc, 0, plc.len() as u32).expect("bin table");
    assert_eq!(bins.chpx(&word, 105), bold);
    assert_eq!(bins.chpx(&word, 109), bold);
    // Past the run's end: nothing, and the run's range stops there.
    assert!(bins.chpx(&word, 110).is_empty());
    assert!(bins.chpx(&word, 4000).is_empty());
    assert!(bins.chpx_run(&word, 105).contains(109) && !bins.chpx_run(&word, 105).contains(110));
}
