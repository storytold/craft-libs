//! The user's macOS custom-paper preferences, projected through the shared bounded plist reader.

use std::io::Read;
use std::path::Path;

use craft_plist::{Limits, Value};

use crate::PrinterPaper;

const INPUT_CAP: usize = 1 << 20;
const PAPER_CAP: usize = 400;
const NAME_CAP: usize = 128;
const SIDE_CAP: f64 = 14_400.0;

pub(super) fn read(path: &Path) -> Vec<PrinterPaper> {
    match std::fs::File::open(path) {
        Ok(file) => read_from(file),
        Err(_) => Vec::new(),
    }
}

fn read_from(reader: impl Read) -> Vec<PrinterPaper> {
    let mut bytes = Vec::new();
    let read = reader.take(INPUT_CAP as u64 + 1).read_to_end(&mut bytes);
    if read.is_err() { Vec::new() } else { parse(&bytes) }
}

fn parse(bytes: &[u8]) -> Vec<PrinterPaper> {
    let limits = Limits { max_input_bytes: INPUT_CAP, max_objects: 16_000, max_nodes: 16_000, max_depth: 16, max_expanded_bytes: 4 << 20 };
    let parsed = if bytes.starts_with(b"bplist00") {
        craft_plist::parse_binary_with_limits(bytes, limits)
    } else {
        craft_plist::parse_xml_with_limits(bytes, limits)
    };
    let Ok(Value::Dict(entries)) = parsed else { return Vec::new() };
    let mut papers = Vec::new();
    for (_, entry) in entries {
        let name = entry.get("name").and_then(Value::as_str).unwrap_or_default();
        // The Unicode line and paragraph separators are not control characters, but they break a line.
        let separators = ['\u{2028}', '\u{2029}'];
        let name = name.trim_matches(separators).chars().filter(|c| !c.is_control());
        let name: String = name.map(|c| if separators.contains(&c) { ' ' } else { c }).take(NAME_CAP).collect();
        let Some((width, height)) = side(entry.get("width")).zip(side(entry.get("height"))) else { continue };
        if name.trim().is_empty() {
            continue;
        }
        let paper = PrinterPaper { name, width, height };
        if !papers.contains(&paper) {
            papers.push(paper);
        }
        if papers.len() == PAPER_CAP {
            break;
        }
    }
    papers.sort_by(|a, b| a.name.cmp(&b.name).then(a.width.total_cmp(&b.width)).then(a.height.total_cmp(&b.height)));
    papers
}

fn side(value: Option<&Value>) -> Option<f64> {
    let points = match value? {
        Value::Integer(n) => *n as f64,
        Value::Real(n) => *n,
        Value::String(n) => n.parse().ok()?,
        _ => return None,
    };
    (points.is_finite() && points > 0.0 && points <= SIDE_CAP).then_some(points)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use craft_ui::testing::trial;

    #[trial]
    fn xml_custom_papers_keep_fractional_points_and_distinct_names() {
        let xml = br#"<?xml version="1.0"?><plist version="1.0"><dict>
            <key>one</key><dict><key>name</key><string>Label</string><key>width</key><real>144.5</real><key>height</key><integer>288</integer></dict>
            <key>duplicate</key><dict><key>name</key><string>Label</string><key>width</key><real>144.5</real><key>height</key><integer>288</integer></dict>
            <key>other</key><dict><key>name</key><string>Envelope</string><key>width</key><string>144.5</string><key>height</key><integer>288</integer></dict>
            <key>invalid</key><dict><key>name</key><string>Bad</string><key>width</key><integer>-10</integer><key>height</key><integer>288</integer></dict>
        </dict></plist>"#;
        assert_eq!(
            parse(xml),
            vec![
                PrinterPaper { name: "Envelope".into(), width: 144.5, height: 288.0 },
                PrinterPaper { name: "Label".into(), width: 144.5, height: 288.0 },
            ]
        );
    }

    /// Fails when a name keeps a line or paragraph separator, or loses the gap between the words on
    /// both sides of one.
    #[trial]
    fn separators_in_a_custom_paper_name_become_spaces() {
        let xml = "<plist version=\"1.0\"><dict><key>id</key><dict><key>name</key><string>Large\u{2028}card\u{2029}stock\u{2028}</string><key>width</key><integer>144</integer><key>height</key><integer>288</integer></dict></dict></plist>";
        assert_eq!(parse(xml.as_bytes()), vec![PrinterPaper { name: "Large card stock".into(), width: 144.0, height: 288.0 }]);
    }

    #[trial]
    fn binary_custom_papers_read_the_same_point_dimensions() {
        // Generated from the synthetic Label dictionary with Python's plistlib, not a user's preferences.
        let binary = b"\x62\x70\x6c\x69\x73\x74\x30\x30\xd1\x01\x02\x58\x70\x61\x70\x65\x72\x2d\x69\x64\xd3\x03\x04\x05\x06\x07\x08\x56\x68\x65\x69\x67\x68\x74\x54\x6e\x61\x6d\x65\x55\x77\x69\x64\x74\x68\x11\x01\x20\x55\x4c\x61\x62\x65\x6c\x23\x40\x62\x10\x00\x00\x00\x00\x00\x08\x0b\x14\x1b\x22\x27\x2d\x30\x36\x00\x00\x00\x00\x00\x00\x01\x01\x00\x00\x00\x00\x00\x00\x00\x09\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x3f";
        assert_eq!(parse(binary), vec![PrinterPaper { name: "Label".into(), width: 144.5, height: 288.0 }]);
    }

    #[trial]
    fn custom_paper_file_reads_valid_sizes_without_changing_the_preferences() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("custompapers.plist");
        let xml = br#"<plist version="1.0"><dict><key>id</key><dict><key>name</key><string>Card</string><key>width</key><integer>144</integer><key>height</key><integer>288</integer></dict></dict></plist>"#;
        std::fs::write(&path, xml).unwrap();
        assert_eq!(read(&path), vec![PrinterPaper { name: "Card".into(), width: 144.0, height: 288.0 }]);
        assert_eq!(std::fs::read(&path).unwrap(), xml);
    }

    #[trial]
    fn custom_paper_entry_and_name_caps_bound_valid_preferences() {
        let mut xml = String::from("<plist version=\"1.0\"><dict>");
        for i in 0..405 {
            xml.push_str(&format!("<key>{i}</key><dict><key>name</key><string>Card{i}</string><key>width</key><integer>144</integer><key>height</key><integer>288</integer></dict>"));
        }
        xml.push_str("</dict></plist>");
        let papers = parse(xml.as_bytes());
        assert_eq!(papers.len(), 400, "the public entry cap applies to otherwise valid preferences");
        let xml = format!(
            "<plist version=\"1.0\"><dict><key>id</key><dict><key>name</key><string>{}</string><key>width</key><integer>144</integer><key>height</key><integer>288</integer></dict></dict></plist>",
            "é".repeat(200)
        );
        let papers = parse(xml.as_bytes());
        assert_eq!(papers.len(), 1);
        assert_eq!(papers[0].name, "é".repeat(128), "the cap counts Unicode characters, not UTF-8 bytes");
    }

    #[trial]
    fn missing_malformed_and_oversized_preferences_add_no_papers() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("custompapers.plist");
        assert!(read(&path).is_empty());
        std::fs::write(&path, b"not a plist").unwrap();
        assert!(read(&path).is_empty());
        std::fs::write(&path, vec![b' '; INPUT_CAP + 1]).unwrap();
        assert!(read(&path).is_empty());
        let mut oversized = std::io::Cursor::new(vec![b' '; INPUT_CAP * 2]);
        assert!(read_from(&mut oversized).is_empty());
        assert_eq!(oversized.position(), INPUT_CAP as u64 + 1, "file input stops after the cap and its overflow sentinel");
        assert!(side(Some(&Value::Real(f64::NAN))).is_none());
        assert!(side(Some(&Value::Real(f64::INFINITY))).is_none());
        assert!(side(Some(&Value::Real(SIDE_CAP + 1.0))).is_none());
    }
}
