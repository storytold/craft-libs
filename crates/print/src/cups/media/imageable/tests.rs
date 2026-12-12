use super::*;
use craft_ui::testing::trial;

#[trial]
fn measured_ppd_margins_distinguish_named_borderless_stock() {
    let ppd = "*PaperDimension A4: \"595 842\"\n*ImageableArea A4: \"10 12 580 820\"\n*ImageableArea A4.Borderless: \"-2 -1 596 844\"\n*PaperDimension A4.Borderless: \"595 842\"";
    assert_eq!(ppd_margins(ppd, "A4", [595.28, 841.89]), Some([10.0, 12.0, 15.0, 22.0]));
    assert_eq!(ppd_margins(ppd, "A4.Borderless", [595.28, 841.89]), Some([0.0; 4]));
    assert_eq!(ppd_margins(ppd, "A4", [612.0, 792.0]), None);
    assert_eq!(ppd_margins(&format!("{ppd}\n*ImageableArea A4: \"0 0 595 842\""), "A4", [595.0, 842.0]), None);
    assert_eq!(ppd_margins(&ppd.replace("580 820", "9 820"), "A4", [595.0, 842.0]), None);
}

fn attr(raw: &mut Vec<u8>, tag: u8, name: &[u8], value: &[u8]) {
    raw.push(tag);
    raw.extend_from_slice(&(name.len() as u16).to_be_bytes());
    raw.extend_from_slice(name);
    raw.extend_from_slice(&(value.len() as u16).to_be_bytes());
    raw.extend_from_slice(value);
}
fn record(raw: &mut Vec<u8>, attr_name: &[u8], key: &str, edges: [i32; 4]) {
    attr(raw, 0x34, attr_name, b"");
    for (name, value) in [("media-key", key), ("media-size-name", "iso_a4_210x297mm")] {
        attr(raw, 0x4a, b"", name.as_bytes());
        attr(raw, 0x44, b"", value.as_bytes());
    }
    attr(raw, 0x4a, b"", b"media-size");
    attr(raw, 0x34, b"", b"");
    for (name, val) in [("x-dimension", 21000i32), ("y-dimension", 29700)] {
        attr(raw, 0x4a, b"", name.as_bytes());
        attr(raw, 0x21, b"", &val.to_be_bytes());
    }
    attr(raw, 0x37, b"", b"");
    for (name, val) in ["media-left-margin", "media-bottom-margin", "media-right-margin", "media-top-margin"].into_iter().zip(edges) {
        attr(raw, 0x4a, b"", name.as_bytes());
        attr(raw, 0x21, b"", &val.to_be_bytes());
    }
    attr(raw, 0x37, b"", b"");
}
#[trial]
fn measured_ipp_margins_require_matching_stock_and_unambiguous_edges() {
    let mut raw = vec![2, 0, 0, 0, 0, 0, 0, 1, 4];
    record(&mut raw, b"media-col-database", "a4_main", [100, 200, 300, 400]);
    record(&mut raw, b"", "a4_borderless", [0; 4]);
    raw.push(3);
    let rows = binary_database(&raw).unwrap();
    let size = [595.28, 841.89];
    let actual = database_margins(&rows, "a4_main", size).unwrap();
    for (edge, mm) in actual.into_iter().zip([1.0, 2.0, 3.0, 4.0]) {
        assert!((edge - mm * POINTS_PER_MM).abs() < 1e-8);
    }
    assert_eq!(database_margins(&rows, "a4_borderless", size), Some([0.0; 4]));
    assert_eq!(database_margins(&rows, "iso_a4_210x297mm", size), None);
    assert_eq!(database_margins(&rows, "a4_main", [612.0, 792.0]), None);
    assert_eq!(database_margins(&rows, "missing", size), None);
    assert!(binary_database(&raw[..raw.len() - 1]).is_none());
}
