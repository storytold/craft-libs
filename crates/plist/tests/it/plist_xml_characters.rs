use craft_plist::{self as plist, Value};

/// XML 1.0 excludes most C0 controls, U+FFFE and U+FFFF from a document, and
/// Expat refuses them whether written literally or as a character reference.
#[test]
fn xml_rejects_characters_outside_the_xml_char_set() {
    for forbidden in ['\u{0}', '\u{1}', '\u{8}', '\u{b}', '\u{c}', '\u{1f}', '\u{fffe}', '\u{ffff}'] {
        let x = forbidden as u32;
        for xml in [
            format!("<plist><string>a{forbidden}b</string></plist>"),
            format!("<plist><string><![CDATA[a{forbidden}b]]></string></plist>"),
            format!("<plist><dict><key>a{forbidden}b</key><string>x</string></dict></plist>"),
            format!("<plist><string>&#{x};</string></plist>"),
            format!("<plist><string>&#x{x:X};</string></plist>"),
        ] {
            assert!(plist::parse_xml(xml.as_bytes()).is_err(), "{x:#x} accepted in {xml:?}");
        }
    }
}

/// The characters Expat accepts still read back unchanged, including astral
/// text and references to the edges of the allowed ranges. A literal carriage
/// return normalizes to a line feed; only `&#13;` keeps it.
#[test]
fn xml_keeps_every_allowed_character() {
    let xml = "<plist><string>\t\n\r\u{20}\u{d7ff}\u{e000}\u{fffd}\u{10ffff}</string></plist>";
    let value = plist::parse_xml(xml.as_bytes()).unwrap();
    assert_eq!(value.as_str(), Some("\t\n\n\u{20}\u{d7ff}\u{e000}\u{fffd}\u{10ffff}"));
    let refs = plist::parse_xml(b"<plist><string>&#9;&#10;&#13;&#x20;&#xD7FF;&#xE000;&#xFFFD;&#x10FFFF;&#x1F600;</string></plist>").unwrap();
    assert_eq!(refs.as_str(), Some("\t\n\r\u{20}\u{d7ff}\u{e000}\u{fffd}\u{10ffff}\u{1f600}"));
    assert!(matches!(plist::parse_xml(b"<plist><string>text</string></plist>"), Ok(Value::String(_))));
}

/// The check covers UTF-16 documents too, whose forbidden code units reach the
/// same decoded text.
#[test]
fn xml_rejects_forbidden_characters_in_utf16_documents() {
    for unit in [0x0000u16, 0x0001, 0xfffe, 0xffff] {
        let mut units: Vec<u16> = "<plist><string>a".encode_utf16().collect();
        units.push(unit);
        units.extend("b</string></plist>".encode_utf16());
        for be in [false, true] {
            let mut bytes = if be { vec![0xfe, 0xff] } else { vec![0xff, 0xfe] };
            for u in &units {
                bytes.extend(if be { u.to_be_bytes() } else { u.to_le_bytes() });
            }
            assert!(plist::parse_xml(&bytes).is_err(), "{unit:#06x} be={be}");
        }
    }
}
