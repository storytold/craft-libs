use craft_plist::{self as plist, Value};

/// Only hex digits belong after the 0x/0X prefix; a sign is part of the decimal form.
#[test]
fn xml_hex_integers_reject_a_sign_after_the_prefix() {
    for text in ["0x-1", "0x+1", "0x-0", "0x+0", "0X-1", "0X+1", "0X-dead"] {
        let xml = format!("<plist><integer>{text}</integer></plist>");
        assert!(plist::parse_xml(xml.as_bytes()).is_err(), "{text}");
    }
}

#[test]
fn xml_hex_and_decimal_integers_keep_the_same_value() {
    for (hex, decimal) in [("0x0", "0"), ("0X1", "1"), ("0x2a", "42"), ("0XdeadBEEF", "3735928559"), ("0x000f", "15")] {
        let hex_xml = format!("<plist><integer>{hex}</integer></plist>");
        let decimal_xml = format!("<plist><integer>{decimal}</integer></plist>");
        let hex_value = plist::parse_xml(hex_xml.as_bytes()).unwrap();
        let decimal_value = plist::parse_xml(decimal_xml.as_bytes()).unwrap();
        assert!(matches!(hex_value, Value::Integer(_)), "{hex}");
        assert_eq!(hex_value, decimal_value, "{hex} vs {decimal}");
    }
}
