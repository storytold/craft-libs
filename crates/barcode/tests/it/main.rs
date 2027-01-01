use craft_barcode::{Correction, code128, qr};

/// The widths are those of the symbology's table for Start B, "PJJ123C", check value 55 and the stop pattern.
#[test]
fn a_code_128_symbol_has_the_published_bar_widths_between_quiet_zones() {
    let symbol = code128("PJJ123C").unwrap();
    let mut widths = String::new();
    let mut end = 10;
    for bar in symbol.bars() {
        if !widths.is_empty() {
            widths += &(bar.x - end).to_string();
        }
        widths += &bar.width.to_string();
        end = bar.x + bar.width;
    }
    assert_eq!(symbol.bars()[0].x, 10);
    assert_eq!(widths, "2112143131211121331121331232212232112211321313213113212331112");
    assert_eq!(symbol.width(), end + 10);
}

#[test]
fn a_qr_code_is_given_as_the_runs_of_its_dark_modules_inside_a_quiet_zone() {
    let symbol = qr("https://example.org/labels/42", Correction::Medium).unwrap();
    let size = symbol.size();
    // The centre of the top left finder pattern.
    assert!(symbol.is_dark(7, 7));
    let runs = symbol.runs();
    for y in 0..size {
        for x in 0..size {
            let covered = runs.iter().filter(|run| run.y == y && (run.x..run.x + run.width).contains(&x)).count();
            assert_eq!(covered, usize::from(symbol.is_dark(x, y)), "module {x},{y}");
            if x < 4 || y < 4 || x >= size - 4 || y >= size - 4 {
                assert!(!symbol.is_dark(x, y), "quiet zone {x},{y}");
            }
        }
    }
    // A run is as long as it can be, so no two in a row touch.
    assert!(runs.windows(2).all(|pair| pair[0].y != pair[1].y || pair[0].x + pair[0].width < pair[1].x));
}
