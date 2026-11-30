//! QR code shapes, from original synthetic documents: each payload kind becomes the text its code
//! carries, and the outline's modules match that text's code.

use craft_affinity::{
    Document, Limits,
    model::{Kind, Path},
    synth::{self, F, Method, tag},
};
use qrcodegen::{QrCode, QrCodeEcc, QrSegment};

/// A document whose one node is a QR code shape in the box (0, 0, 10, 20), with a payload object of
/// `class` and `fields` (or, with `class` `None`, the shape's own `fields`).
fn read(class: Option<&[u8; 4]>, fields: Vec<(&[u8; 4], F)>) -> Document {
    read_shared(class, fields, 1)
}

fn read_shared(class: Option<&[u8; 4]>, fields: Vec<(&[u8; 4], F)>, count: u32) -> Document {
    let fields: Vec<_> = fields.into_iter().map(|(t, v)| (tag(t), v)).collect();
    let shape_fields = match class {
        Some(class) => vec![(tag(b"payl"), F::Def(102, vec![tag(class), tag(b"QRPL")], fields))],
        None => fields,
    };
    let shape = F::Def(
        100,
        vec![tag(b"ShpN")],
        vec![(tag(b"ShpB"), F::F64s(vec![0.0, 0.0, 10.0, 20.0])), (tag(b"Shpe"), F::Def(101, vec![tag(b"SpQR"), tag(b"Shpe")], shape_fields))],
    );
    let mut shapes = vec![shape];
    for i in 1..count {
        shapes.push(F::Def(
            200 + 2 * i,
            vec![tag(b"ShpN")],
            vec![
                (tag(b"ShpB"), F::F64s(vec![0.0, 0.0, 10.0, 20.0])),
                (tag(b"Shpe"), F::Def(201 + 2 * i, vec![tag(b"SpQR"), tag(b"Shpe")], vec![(tag(b"payl"), F::Ref(102))])),
            ],
        ));
    }
    let data = synth::stream(&[(
        tag(b"DocR"),
        F::Def(
            1,
            vec![tag(b"DocN")],
            vec![(
                tag(b"Chld"),
                F::Shared(vec![F::Def(
                    2,
                    vec![tag(b"Sprd")],
                    vec![(tag(b"SprB"), F::F64s(vec![0.0, 0.0, 400.0, 300.0])), (tag(b"Chld"), F::Shared(shapes))],
                )]),
            )],
        ),
    )]);
    let bytes = synth::container(&[("doc.dat", &data, Method::Zlib)], None);
    craft_affinity::read(&bytes, Limits::default()).unwrap()
}

fn s(v: &str) -> F {
    F::Str(v.to_owned())
}

fn strs(v: &[&str]) -> F {
    F::Strs(v.iter().map(|s| (*s).to_owned()).collect())
}

/// The shape's modules, sampled at their centers with the even-odd rule.
fn modules(path: &Path, size: usize) -> Vec<Vec<bool>> {
    let edges: Vec<_> = path
        .subpaths
        .iter()
        .flat_map(|sp| {
            let points: Vec<_> = std::iter::once(sp.start).chain(sp.segments.iter().map(|s| s[2])).collect();
            (0..points.len()).map(move |i| (points[i], points[(i + 1) % points.len()])).collect::<Vec<_>>()
        })
        .collect();
    let (mx, my) = (10.0 / size as f64, 20.0 / size as f64);
    (0..size)
        .map(|row| {
            let y = (row as f64 + 0.5) * my;
            let mut crossings: Vec<_> =
                edges.iter().filter(|(a, b)| (a.y > y) != (b.y > y)).map(|(a, b)| a.x + (y - a.y) * (b.x - a.x) / (b.y - a.y)).collect();
            crossings.sort_by(f64::total_cmp);
            (0..size)
                .map(|col| {
                    let x = (col as f64 + 0.5) * mx;
                    (crossings.len() - crossings.partition_point(|crossing| *crossing <= x)) % 2 == 1
                })
                .collect()
        })
        .collect()
}

/// The document's QR code carries exactly `text`: its outline is that text's code, filled even-odd,
/// stretched over the whole box.
#[track_caller]
fn carries(document: &Document, text: &str) {
    assert!(document.warnings.is_empty(), "{:?}", document.warnings);
    let Kind::Shape { path, even_odd, .. } = &document.spreads[0].nodes[0].kind else { panic!("no shape") };
    assert!(*even_odd);
    let code = if text.is_ascii() {
        QrCode::encode_text(text, QrCodeEcc::Low)
    } else {
        QrCode::encode_segments(&[QrSegment::make_eci(26), QrSegment::make_bytes(text.as_bytes())], QrCodeEcc::Low)
    }
    .unwrap();
    let size = code.size() as usize;
    let want: Vec<Vec<bool>> = (0..code.size()).map(|y| (0..code.size()).map(|x| code.get_module(x, y)).collect()).collect();
    assert_eq!(modules(path, size), want, "the modules of {text:?}");
    for p in path.subpaths.iter().flat_map(|sp| std::iter::once(sp.start).chain(sp.segments.iter().flatten().copied())) {
        assert!((0.0..=10.0).contains(&p.x) && (0.0..=20.0).contains(&p.y), "{p:?}");
    }
    // The finder patterns reach every corner of the box.
    let points: Vec<_> = path.subpaths.iter().map(|sp| sp.start).collect();
    assert!(points.iter().any(|p| p.x == 0.0 && p.y == 0.0));
}

#[test]
fn text_and_url_codes_are_their_content() {
    carries(&read(Some(b"QRTX"), vec![(b"text", s("HELLO WORLD"))]), "HELLO WORLD");
    carries(&read(Some(b"QRTX"), vec![(b"text", s(" 0123 "))]), " 0123 ");
    carries(&read(Some(b"QRTX"), vec![]), "");
    // Older documents keep plain text on the shape itself.
    carries(&read(None, vec![(b"Payl", s("legacy"))]), "legacy");
    // A shape changed from one payload to another keeps a stale first one; the last one counts.
    let payload = |id, text: &str| F::Def(id, vec![tag(b"QRTX"), tag(b"QRPL")], vec![(tag(b"text"), s(text))]);
    carries(&read(None, vec![(b"payl", payload(110, "old")), (b"payl", payload(111, "new"))]), "new");
    // A URL loses its outer spaces, tabs and line feeds, and is escaped: a backslash becomes a
    // slash, a space and other bytes outside the URL characters become %XX, and only a % that
    // starts a hex escape stays.
    carries(&read(Some(b"QRUR"), vec![(b"url ", s("\t https://e.x/a b\\c%41%zz\u{e9}[]#\n"))]), "https://e.x/a%20b/c%41%25zz%C3%A9[]#");
}

#[test]
fn text_uses_the_complete_payload_and_its_encoding_mode() {
    carries(&read(Some(b"QRTX"), vec![(b"text", s(&"7".repeat(4000)))]), &"7".repeat(4000));
    carries(&read(Some(b"QRTX"), vec![(b"text", s(&"A".repeat(4000)))]), &"A".repeat(4000));
}

#[test]
fn non_ascii_text_uses_a_utf8_eci_segment() {
    let text = "caf\u{e9}";
    let document = read(Some(b"QRTX"), vec![(b"text", s(text))]);
    carries(&document, text);
    let Kind::Shape { path, .. } = &document.spreads[0].nodes[0].kind else { panic!("no shape") };
    let without_eci = QrCode::encode_text(text, QrCodeEcc::Low).unwrap();
    let plain: Vec<Vec<bool>> = (0..without_eci.size()).map(|y| (0..without_eci.size()).map(|x| without_eci.get_module(x, y)).collect()).collect();
    assert_ne!(modules(path, without_eci.size() as usize), plain);
}

#[test]
fn utf8_eci_header_counts_toward_capacity() {
    let text = format!("{}\u{e9}", "x".repeat(2951));
    assert!(QrCode::encode_text(&text, QrCodeEcc::Low).is_ok());
    unreadable(&read(Some(b"QRTX"), vec![(b"text", s(&text))]));
}

#[test]
fn oversized_content_is_the_bounding_ellipse() {
    for value in ["7".repeat(7090), "A".repeat(4297), "x".repeat(2954), "\u{e9}".repeat(1500)] {
        unreadable(&read(Some(b"QRTX"), vec![(b"text", s(&value))]));
        unreadable(&read(None, vec![(b"Payl", s(&value))]));
    }
    unreadable(&read(Some(b"QRUR"), vec![(b"url ", s(&format!("https://e.x/{}x", " ".repeat(2363))))]));
    let mail = read(Some(b"QREM"), vec![(b"addr", s("a")), (b"subj", s(&" ".repeat(2364))), (b"body", s("b"))]);
    unreadable(&mail);
    let sms = read(Some(b"QRSM"), vec![(b"numb", s("12")), (b"mesg", s(&" ".repeat(2364)))]);
    unreadable(&sms);
}

#[test]
fn query_fields_require_every_character_to_fit() {
    for (class, field, prefix, recipient) in [
        (b"QRSM", b"mesg", "sms:12?body=", b"numb"),
        (b"QREM", b"subj", "mailto:a?subject=", b"addr"),
        (b"QREM", b"body", "mailto:a?body=", b"addr"),
        (b"QRWA", b"mesg", "https://wa.me/12?text=", b"numb"),
    ] {
        for remaining in [2, 5, 6] {
            let padding = "x".repeat(2953 - prefix.len() - remaining);
            let value = format!("{padding}\u{e9}z");
            let document = read(Some(class), vec![(recipient, s(if recipient == b"addr" { "a" } else { "12" })), (field, s(&value))]);
            unreadable(&document);
        }
    }
}

#[test]
fn mail_recipients_percent_encode_reserved_and_utf8_bytes() {
    carries(&read(Some(b"QREM"), vec![(b"addr", s("unlikely?address@example.com"))]), "mailto:unlikely%3Faddress@example.com");
    carries(
        &read(Some(b"QREM"), vec![(b"addr", s("a%?#& \u{e9};=/[]@example.com")), (b"subj", s("hello"))]),
        "mailto:a%25%3F%23%26%20%C3%A9%3B%3D%2F%5B%5D@example.com?subject=hello",
    );
}

#[test]
fn mail_recipient_lists_keep_literal_comma_separators() {
    carries(
        &read(Some(b"QREM"), vec![(b"addr", s("a?@example.com,b\u{e9}@example.com")), (b"subj", s("Hi"))]),
        "mailto:a%3F@example.com,b%C3%A9@example.com?subject=Hi",
    );
}

#[test]
fn mail_recipient_lists_encode_commas_inside_quotes() {
    for (address, expected) in [
        (r#""last,first"@example.com,b@example.com"#, "mailto:%22last%2Cfirst%22@example.com,b@example.com"),
        (r#""last\",first"@example.com,b@example.com"#, "mailto:%22last%5C%22%2Cfirst%22@example.com,b@example.com"),
        (r#""last\\"@example.com,b@example.com"#, "mailto:%22last%5C%5C%22@example.com,b@example.com"),
    ] {
        carries(&read(Some(b"QREM"), vec![(b"addr", s(address))]), expected);
    }
}

#[test]
fn mail_recipient_lists_trim_spaces_after_separators() {
    carries(&read(Some(b"QREM"), vec![(b"addr", s("a@example.com, b@example.com"))]), "mailto:a@example.com,b@example.com");
}

#[test]
fn mail_recipients_encode_at_signs_inside_quotes() {
    carries(&read(Some(b"QREM"), vec![(b"addr", s(r#""not@me"@example.org"#))]), "mailto:%22not%40me%22@example.org");
}

#[test]
fn content_limits_apply_to_selected_and_formatted_fields() {
    let padding = " ".repeat(7090);
    carries(&read(Some(b"QRDM"), vec![(b"pvvl", s("preview")), (b"dfld", s(&padding))]), "preview");
    carries(&read(Some(b"QRDM"), vec![(b"pvvl", s(&format!("{padding}preview{padding}")))]), "preview");
    carries(&read(Some(b"QRFT"), vec![(b"reci", s(&format!("{padding}a@b.example{padding}")))]), "facetime:a@b.example");
    carries(&read(Some(b"QRPH"), vec![(b"numb", s(&format!("1{padding}2")))]), "tel:12");
    carries(&read(Some(b"QRLO"), vec![(b"lat ", s(&format!("{padding}+1{padding}"))), (b"long", s("2"))]), "geo:1,2");
    carries(&read(Some(b"QRWA"), vec![(b"numb", s(&format!("1x{padding}")))]), "https://wa.me/1");
    carries(&read(Some(b"QRTX"), vec![(b"text", s("short")), (b"dfld", s(&padding))]), "short");
}

#[test]
fn phone_message_and_mail_codes() {
    // RFC 3966: a `tel` URI has no spaces; its separators and parameters stay.
    carries(&read(Some(b"QRPH"), vec![(b"numb", s(" +1 (555) 010-2;ext=42 "))]), "tel:+1(555)010-2;ext=42");
    // RFC 5724: an `sms` URI carries the message as a `body` field of unreserved characters.
    carries(&read(Some(b"QRSM"), vec![(b"numb", s(" 123 ")), (b"mesg", s("Hi: there; ok+"))]), "sms:123?body=Hi%3A%20there%3B%20ok%2B");
    carries(&read(Some(b"QRSM"), vec![(b"numb", s("123"))]), "sms:123");
    carries(&read(Some(b"QRSM"), vec![(b"numb", s("12345"))]), "sms:12345");
    carries(&read(Some(b"QRSM"), vec![(b"numb", s("123;phone-context=+1"))]), "sms:123;phone-context=+1");
    carries(&read(Some(b"QRSM"), vec![(b"numb", s("+15550100"))]), "sms:+15550100");
    carries(&read(Some(b"QRFT"), vec![(b"reci", s(" a@b.example\n"))]), "facetime:a@b.example");
    // RFC 6068: `&`, `=`, `/`, `?` and `#` in a header field value are percent-encoded.
    let mail = read(Some(b"QREM"), vec![(b"addr", s("a@b.example")), (b"subj", s("Hi & \"you\"")), (b"body", s("1\n2 = ok%/?#"))]);
    carries(&mail, "mailto:a@b.example?subject=Hi%20%26%20%22you%22&body=1%0D%0A2%20%3D%20ok%25%2F%3F%23");
    carries(&read(Some(b"QREM"), vec![(b"addr", s("a@b.example")), (b"body", s("only"))]), "mailto:a@b.example?body=only");
    carries(&read(Some(b"QRWA"), vec![(b"numb", s("+1 555-0100")), (b"mesg", s("a<b>"))]), "https://wa.me/15550100?text=a%3Cb%3E");
    carries(&read(Some(b"QRWA"), vec![(b"numb", s("1"))]), "https://wa.me/1");
}

#[test]
fn mail_body_normalizes_every_line_break_to_crlf() {
    for newline in ["\r\n", "\n", "\r"] {
        carries(
            &read(Some(b"QREM"), vec![(b"addr", s("a@b.example")), (b"body", s(&format!("{newline}one{newline}{newline}two{newline}")))]),
            "mailto:a@b.example?body=%0D%0Aone%0D%0A%0D%0Atwo%0D%0A",
        );
    }
}

#[test]
fn whatsapp_numbers_stop_before_extensions_and_other_separators() {
    carries(&read(Some(b"QRWA"), vec![(b"numb", s("1555\t0100"))]), "https://wa.me/15550100");
    for suffix in ["", " ext 42", "x42", ";ext=42", ",42", "/42", "\u{e9}42"] {
        let number = format!(" +1 (555) 010-2.3{suffix}");
        carries(&read(Some(b"QRWA"), vec![(b"numb", s(&number)), (b"mesg", s("Hi there"))]), "https://wa.me/155501023?text=Hi%20there");
    }
    for number in ["", "ext42", ";42"] {
        carries(&read(Some(b"QRWA"), vec![(b"numb", s(number))]), "https://wa.me/");
    }
}

#[test]
fn location_network_and_event_codes() {
    // RFC 5870: a `geo` URI, numbers without a `+`.
    carries(&read(Some(b"QRLO"), vec![(b"lat ", s("+51.5")), (b"long", s("-0.125")), (b"hite", s("12"))]), "geo:51.5,-0.125,12");
    carries(&read(Some(b"QRLO"), vec![(b"lat ", s("1")), (b"long", s("+2"))]), "geo:1,2");
    // The ZXing Wi-Fi form escapes `\`, `;`, `,`, `"` and `:`, and leaves `T` and `H` out when
    // there is no encryption type or the network is not hidden.
    let wifi = |encryption: Option<u16>, hidden: bool| {
        let mut fields = vec![(b"ssid", s("Net;1.a")), (b"pass", s("p:a,s\"\\")), (b"hddn", F::Bool(hidden))];
        if let Some(e) = encryption {
            fields.push((b"encr", F::Enum(e, 0)));
        }
        read(Some(b"QRWF"), fields)
    };
    carries(&wifi(Some(0), false), "WIFI:S:Net\\;1.a;P:p\\:a\\,s\\\"\\\\;;");
    carries(&wifi(Some(1), true), "WIFI:T:WEP;S:Net\\;1.a;P:p\\:a\\,s\\\"\\\\;H:true;;");
    carries(&wifi(None, false), "WIFI:T:WPA;S:Net\\;1.a;P:p\\:a\\,s\\\"\\\\;;");
    carries(&wifi(Some(2), false), "WIFI:T:WPA;S:Net\\;1.a;P:p\\:a\\,s\\\"\\\\;;");
    for encryption in [3, 7, u16::MAX] {
        unreadable(&wifi(Some(encryption), false));
    }
    carries(&read(Some(b"QRWF"), vec![(b"ssid", s("x"))]), "WIFI:T:WPA;S:x;;");
    // RFC 5545: a VEVENT whose text values are escaped (section 3.3.11), whose URL is a URI and
    // whose stored date-times become DTSTART and DTEND.
    let event = read(
        Some(b"QREV"),
        vec![
            (b"name", s("Meet; plan, 1\\2")),
            (b"loca", s("Room 1")),
            (b"url ", s("https://e.x/a b")),
            (b"desc", s("one\r\ntwo\nthree")),
            (b"stim", s("20300101T090000")),
            (b"etim", s("20300101T100000")),
        ],
    );
    carries(
        &event,
        "BEGIN:VEVENT\r\nSUMMARY:Meet\\; plan\\, 1\\\\2\r\nLOCATION:Room 1\r\nURL:https://e.x/a%20b\r\nDESCRIPTION:one\\ntwo\\nthree\r\n\
         DTSTART:20300101T090000\r\nDTEND:20300101T100000\r\nEND:VEVENT\r\n",
    );
    // A date is marked as one; properties without a value, and an end in another form, are left out.
    let mut event = read(Some(b"QREV"), vec![(b"name", s("Meet")), (b"stim", s("20300102")), (b"etim", s("20300101Z"))]);
    assert_eq!(event.warnings, ["event QR codes with an invalid end (imported without the end)"]);
    event.warnings.clear();
    carries(&event, "BEGIN:VEVENT\r\nSUMMARY:Meet\r\nDTSTART;VALUE=DATE:20300102\r\nEND:VEVENT\r\n");
    // A data merge field shows its preview value (escaped when it is a web address), or its name.
    carries(&read(Some(b"QRDM"), vec![(b"dfld", s("Field")), (b"pvvl", s(""))]), "Field");
    carries(&read(Some(b"QRDM"), vec![(b"dfld", s("Field")), (b"pvvl", s(" value "))]), "value");
    carries(&read(Some(b"QRDM"), vec![(b"dfld", s("Field")), (b"pvvl", s("HTTPS://e.x/a b"))]), "HTTPS://e.x/a%20b");
}

#[test]
fn event_starts_accept_valid_calendar_dates_and_clock_limits() {
    for start in [
        "19000228",
        "20000229",
        "20240229",
        "20300430",
        "24000229",
        "20300101T000000",
        "20300101T235959Z",
        "20300630T235960Z",
        "20300630T235960",
        "20300101T000060",
        "20300101T095960",
        "20300101T235860",
    ] {
        let parameter = if start.len() == 8 { ";VALUE=DATE" } else { "" };
        carries(&read(Some(b"QREV"), vec![(b"stim", s(start))]), &format!("BEGIN:VEVENT\r\nDTSTART{parameter}:{start}\r\nEND:VEVENT\r\n"));
    }
}

#[test]
fn event_ends_require_a_matching_form_and_later_value() {
    for (start, end, include) in [
        ("20300101", "20300102", true),
        ("20300101T090000", "20300101T100000", true),
        ("20300101T090000Z", "20300101T100000Z", true),
        ("20300630T235959Z", "20300630T235960Z", true),
        ("20300630T235959", "20300630T235960", true),
        ("20300101T000000", "20300101T000060", true),
        ("20300101T090000Z", "20300101T095960Z", false),
        ("20300101T090000", "20300101T235860", true),
        ("20300101", "20300101T100000", false),
        ("20300101T090000", "20300102", false),
        ("20300101T090000", "20300101T100000Z", false),
        ("20300101T090000Z", "20300101T100000", false),
        ("20300101", "20300101", false),
        ("20300102", "20300101", false),
        ("20300101T090000", "20300101T090000", false),
        ("20300101T090000", "20300101T080000", false),
        ("20300101T090000Z", "20300101T090000Z", false),
        ("20300101T090000Z", "20300101T080000Z", false),
        ("20300101", "20300230", false),
        ("20300101T090000", "20300101T250000", false),
        ("20300101", "", false),
    ] {
        let parameter = if start.len() == 8 { ";VALUE=DATE" } else { "" };
        let end_line = if include { format!("DTEND{parameter}:{end}\r\n") } else { String::new() };
        let mut document = read(Some(b"QREV"), vec![(b"stim", s(start)), (b"etim", s(end))]);
        assert_eq!(document.warnings.is_empty(), include || end.is_empty());
        if !include && !end.is_empty() {
            assert_eq!(document.warnings, ["event QR codes with an invalid end (imported without the end)"]);
            document.warnings.clear();
        }
        carries(&document, &format!("BEGIN:VEVENT\r\nDTSTART{parameter}:{start}\r\n{end_line}END:VEVENT\r\n"));
    }
}

#[test]
fn contact_dates_convert_only_the_extended_syntax() {
    for (stored, expected) in [
        ("1995-10-31T22:27:10Z", "19951031T222710Z"),
        ("1995-10-31T22:27:10", "19951031T222710"),
        ("19951031T222710Z", "19951031T222710Z"),
        ("1995-10-31", "19951031"),
        ("1995-10-31T22:27:10z", "1995-10-31T22:27:10z"),
        ("1995-10-31t22:27:10Z", "1995-10-31t22:27:10Z"),
        ("1995-10-31T22:27:10+01:00", "19951031T222710+0100"),
        ("1995-10-31T22:27:10-05:00", "19951031T222710-0500"),
        ("1995-10-31T22:27:10+0100", "19951031T222710+0100"),
        ("1995-10-31T22:27:10-0500", "19951031T222710-0500"),
        ("1995-10-31T22:27:10+01", "19951031T222710+01"),
        ("1995-10-31T22:27:10-05", "19951031T222710-05"),
        ("1995-10-31T22:27:10+0x:00", "1995-10-31T22:27:10+0x:00"),
        ("1995-10-31T22:27:10+01:00Z", "1995-10-31T22:27:10+01:00Z"),
        ("1995-10-31T22:27:10-05000", "1995-10-31T22:27:10-05000"),
        ("1995-10-31Z", "1995-10-31Z"),
        ("--01-02", "--0102"),
        ("2000-0x-02", "2000-0x-02"),
        ("1995-10-31T22:27:10.5Z", "19951031T222710Z"),
        ("1995-10-31T22:27:10,5Z", "19951031T222710Z"),
        ("1995-10-31T22:27:10.125", "19951031T222710"),
        ("1995-10-31T22:27:10,125+01:00", "19951031T222710+0100"),
        ("1995-10-31T22:27:10.125-0500", "19951031T222710-0500"),
        ("1995-10-31T22:27:10.Z", "1995-10-31T22:27:10.Z"),
        ("1995-10-31T22:27:10,xZ", "1995-10-31T22:27:10,xZ"),
        ("1995-10-31T22:27:1Z", "1995-10-31T22:27:1Z"),
        ("1995-10-31T22:27:x0Z", "1995-10-31T22:27:x0Z"),
        ("1995/10/31T22:27:10Z", "1995/10/31T22:27:10Z"),
        ("1995-10-31T22-27-10Z", "1995-10-31T22-27-10Z"),
        ("\u{e9}995-10-31T22:27:10Z", "\u{e9}995-10-31T22:27:10Z"),
    ] {
        carries(
            &read(Some(b"QRCA"), vec![(b"bday", s(stored))]),
            &format!("BEGIN:VCARD\r\nVERSION:4.0\r\nFN:\r\nN:;;;;\r\nBDAY:{expected}\r\nEND:VCARD\r\n"),
        );
    }
}

#[test]
fn event_text_removes_controls_and_keeps_escaped_line_breaks() {
    let controls: String = (0u8..=31).filter(|&c| !matches!(c, b'\t' | b'\r' | b'\n')).chain(std::iter::once(127)).map(char::from).collect();
    let value = format!("one{controls}\u{85}two\tthree\r\nfour\rfive\nsix\\;, ");
    let document = read(Some(b"QREV"), vec![(b"name", s(&value)), (b"loca", s(&value)), (b"desc", s(&value)), (b"stim", s("20300102"))]);
    carries(
        &document,
        "BEGIN:VEVENT\r\nSUMMARY:one\u{85}two\tthree\\nfour\\nfive\\nsix\\\\\\;\\,\r\n\
         LOCATION:one\u{85}two\tthree\\nfour\\nfive\\nsix\\\\\\;\\,\r\n\
         DESCRIPTION:one\u{85}two\tthree\\nfour\\nfive\\nsix\\\\\\;\\, \r\nDTSTART;VALUE=DATE:20300102\r\nEND:VEVENT\r\n",
    );
    for (field, property) in [(b"name", "SUMMARY"), (b"loca", "LOCATION"), (b"desc", "DESCRIPTION")] {
        carries(
            &read(Some(b"QREV"), vec![(field, s("one\r\0\ntwo")), (b"stim", s("20300102"))]),
            &format!("BEGIN:VEVENT\r\n{property}:one\\n\\ntwo\r\nDTSTART;VALUE=DATE:20300102\r\nEND:VEVENT\r\n"),
        );
    }
}

#[test]
fn event_text_limits_apply_before_removing_controls() {
    for (field, property) in [(b"name", "SUMMARY"), (b"loca", "LOCATION"), (b"desc", "DESCRIPTION")] {
        for control in ["\0", "\x7f"] {
            let within_limit = format!("a{}b", control.repeat((7089 - 2) / control.len()));
            carries(
                &read(Some(b"QREV"), vec![(field, s(&within_limit)), (b"stim", s("20300102"))]),
                &format!("BEGIN:VEVENT\r\n{property}:ab\r\nDTSTART;VALUE=DATE:20300102\r\nEND:VEVENT\r\n"),
            );
            let oversized = control.repeat(7090 / control.len());
            unreadable(&read(Some(b"QREV"), vec![(field, s(&oversized)), (b"stim", s("20300102"))]));
        }
    }
}

#[test]
fn contact_birthdays_without_a_year_use_basic_dates() {
    for (stored, expected) in [("--01-02", "--0102"), ("--0102", "--0102"), ("--02-29", "--0229"), ("--0229", "--0229")] {
        carries(
            &read(Some(b"QRCA"), vec![(b"bday", s(stored))]),
            &format!("BEGIN:VCARD\r\nVERSION:4.0\r\nFN:\r\nN:;;;;\r\nBDAY:{expected}\r\nEND:VCARD\r\n"),
        );
    }
}

#[test]
fn exponent_coordinates_use_the_existing_warning_paths() {
    for (latitude, longitude, altitude) in [("1e-5", "0", ""), ("0", "4.5E1", ""), ("0", "0", "+1e2")] {
        unreadable(&read(Some(b"QRLO"), vec![(b"lat ", s(latitude)), (b"long", s(longitude)), (b"hite", s(altitude))]));
        let stored = if altitude.is_empty() { format!("{latitude};{longitude}") } else { format!("{latitude};{longitude};{altitude}") };
        for value in [stored.clone(), format!("geo:{};u=1", stored.replace(';', ","))] {
            let mut document = read(Some(b"QRCA"), vec![(b"geo0", s(&value))]);
            omitted_contact_properties(&mut document);
            carries(&document, "BEGIN:VCARD\r\nVERSION:4.0\r\nFN:\r\nN:;;;;\r\nEND:VCARD\r\n");
        }
    }
}

#[test]
fn contact_revisions_require_a_basic_timestamp_after_conversion() {
    for (stored, expected) in [
        ("1995-10-31T22:27:10.5Z", Some("19951031T222710Z")),
        ("1995-10-31T22:27:10,5Z", Some("19951031T222710Z")),
        ("1995-10-31T22:27:10.125-05:00", Some("19951031T222710-0500")),
        ("1995-10-31T22:27:10+01", Some("19951031T222710+01")),
        ("1995-10-31T22:27:10.125-05", Some("19951031T222710-05")),
        ("1995-10-31T22:27:10", Some("19951031T222710")),
        ("19951031T222710+01", Some("19951031T222710+01")),
        ("19951031T222710Z", Some("19951031T222710Z")),
        ("", None),
        ("1995-10-31", None),
        ("19951031", None),
        ("1995-10-31T22:27:10z", None),
        ("1995-10-31t22:27:10Z", None),
        ("1995-10-31T22:27:10.Z", None),
        ("1995-10-31T22:27:10,xZ", None),
        ("1995-10-31T22:27:10.5+0x:00", None),
        ("1995-02-30T22:27:10Z", None),
        ("19951031T242710Z", None),
        ("19951031T226010Z", None),
        ("19951031T222761Z", None),
        ("19951031T222710+2400", None),
        ("19951031T222710-0560", None),
        ("\u{e9}9951031T222710Z", None),
    ] {
        let revision = expected.map_or_else(String::new, |value| format!("REV:{value}\r\n"));
        let mut document = read(Some(b"QRCA"), vec![(b"revn", s(stored))]);
        if !stored.is_empty() && expected.is_none() {
            omitted_contact_properties(&mut document);
        }
        carries(&document, &format!("BEGIN:VCARD\r\nVERSION:4.0\r\nFN:\r\nN:;;;;\r\n{revision}END:VCARD\r\n"));
    }
}

#[test]
fn contact_geo_supports_only_three_delimited_components() {
    for (stored, expected) in [(" +1 ; +2 ", "geo:1,2"), ("+1,+2;+3", "geo:1,2,3"), ("GEO:1,2,3", "GEO:1,2,3")] {
        carries(
            &read(Some(b"QRCA"), vec![(b"geo0", s(stored))]),
            &format!("BEGIN:VCARD\r\nVERSION:4.0\r\nFN:\r\nN:;;;;\r\nGEO:{expected}\r\nEND:VCARD\r\n"),
        );
    }
    for stored in ["1;2;3;4", "1,2,3,4", "1;2,3;4", "geo:1,2,3,4", "GEO:1,2,3,4;u=1"] {
        let mut document = read(Some(b"QRCA"), vec![(b"geo0", s(stored))]);
        omitted_contact_properties(&mut document);
        carries(&document, "BEGIN:VCARD\r\nVERSION:4.0\r\nFN:\r\nN:;;;;\r\nEND:VCARD\r\n");
    }
    for stored in [";".repeat(7090), "1".repeat(7090), format!("geo:{}", "1".repeat(7086))] {
        unreadable(&read(Some(b"QRCA"), vec![(b"geo0", s(&stored))]));
    }
}

#[test]
fn location_coordinates_require_finite_values_in_range() {
    for (latitude, longitude, altitude) in [
        ("90.01", "0", ""),
        ("-90.01", "0", ""),
        ("0", "180.01", ""),
        ("0", "-180.01", ""),
        ("NaN", "0", ""),
        ("0", "inf", ""),
        ("0", "0", "-inf"),
        ("0", "0", "NaN"),
        ("", "0", ""),
        ("0", "north", ""),
    ] {
        unreadable(&read(Some(b"QRLO"), vec![(b"lat ", s(latitude)), (b"long", s(longitude)), (b"hite", s(altitude))]));
    }
    carries(&read(Some(b"QRLO"), vec![(b"lat ", s("-90")), (b"long", s("180")), (b"hite", s("-10"))]), "geo:-90,180,-10");
    carries(&read(Some(b"QRLO"), vec![(b"lat ", s("90")), (b"long", s("-180"))]), "geo:90,-180");
}

#[test]
fn contact_geo_omits_invalid_coordinates() {
    for stored in ["91;0", "-91;0", "0;181", "0;-181", "NaN;0", "0;inf", "0;0;NaN", "0;0;inf", "north;0", "1", "1;", "1;2;"] {
        for value in [stored.to_owned(), format!("geo:{}", stored.replace(';', ","))] {
            let mut document = read(Some(b"QRCA"), vec![(b"geo0", s(&value))]);
            omitted_contact_properties(&mut document);
            carries(&document, "BEGIN:VCARD\r\nVERSION:4.0\r\nFN:\r\nN:;;;;\r\nEND:VCARD\r\n");
        }
    }
    for (stored, expected) in [("-90;180;-10", "geo:-90,180,-10"), ("geo:90,-180", "geo:90,-180")] {
        carries(
            &read(Some(b"QRCA"), vec![(b"geo0", s(stored))]),
            &format!("BEGIN:VCARD\r\nVERSION:4.0\r\nFN:\r\nN:;;;;\r\nGEO:{expected}\r\nEND:VCARD\r\n"),
        );
    }
}

#[test]
fn contact_stored_fields_must_fit_before_trimming_or_escaping() {
    unreadable(&read(Some(b"QRCA"), vec![(b"fnam", s(&" ".repeat(7090)))]));
    let padding = " ".repeat(3545);
    unreadable(&read(Some(b"QRCA"), vec![(b"pref", s(&padding)), (b"lnam", s(&padding))]));
    unreadable(&read(Some(b"QRCA"), vec![(b"fons", strs(&[&padding, &padding]))]));
    unreadable(&read(Some(b"QRCA"), vec![(b"adds", strs(&[&padding])), (b"cits", strs(&[&padding]))]));
}

#[test]
fn contact_cards_omit_properties_with_unescaped_control_characters() {
    let mut card = read(
        Some(b"QRCA"),
        vec![
            (b"lang", s("en\r\nEMAIL:extra@example.com")),
            (b"tzon", s("-05:00\r\nEMAIL:tz@example.com")),
            (b"bday", s("2000-01-02\r\nEMAIL:bday@example.com")),
            (b"revn", s("2000-01-02T03:04:05Z\r\nEMAIL:rev@example.com")),
            (b"geo0", s("geo:1,2;\r\nEMAIL:x@example.com")),
        ],
    );
    let expected = "BEGIN:VCARD\r\nVERSION:4.0\r\nFN:\r\nN:;;;;\r\nEND:VCARD\r\n";
    omitted_contact_properties(&mut card);
    carries(&card, expected);
    // A tab is white space a vCard value may hold (RFC 6350, section 3.3).
    for control in (0u8..=31).filter(|&b| b != b'\t').chain(std::iter::once(127)) {
        for tag in [b"lang", b"tzon", b"bday", b"revn", b"geo0", b"note"] {
            if tag == b"note" && matches!(control, b'\r' | b'\n') {
                continue;
            }
            let value = format!("{}{}extra", if tag == b"geo0" { "geo:1,2;" } else { "value" }, char::from(control));
            let mut document = read(Some(b"QRCA"), vec![(tag, s(&value))]);
            omitted_contact_properties(&mut document);
            carries(&document, expected);
        }
    }
}

#[track_caller]
fn omitted_contact_properties(document: &mut Document) {
    assert_eq!(document.warnings, ["contact QR codes with properties that could not be written (imported without them)"]);
    document.warnings.clear();
}

#[test]
fn contact_names_with_control_characters_are_unreadable() {
    for control in (0u8..=31).filter(|&b| !matches!(b, b'\t' | b'\r' | b'\n')).chain(std::iter::once(127)) {
        for tag in [b"pref", b"fnam", b"lnam", b"suff"] {
            for value in [format!("name{}extra", char::from(control)), format!("{}name", char::from(control))] {
                unreadable(&read(Some(b"QRCA"), vec![(tag, s(&value))]));
            }
        }
    }
    carries(
        &read(Some(b"QRCA"), vec![(b"fnam", s("given\tname"))]),
        "BEGIN:VCARD\r\nVERSION:4.0\r\nFN:given\tname\r\nN:;given\tname;;;\r\nEND:VCARD\r\n",
    );
}

#[test]
fn contact_names_escape_line_breaks() {
    for newline in ["\r", "\n", "\r\n"] {
        for (tag, structured) in
            [(b"pref", ";;;given\\nname;"), (b"fnam", ";given\\nname;;;"), (b"lnam", "given\\nname;;;;"), (b"suff", ";;;;given\\nname")]
        {
            carries(
                &read(Some(b"QRCA"), vec![(tag, s(&format!("given{newline}name")))]),
                &format!("BEGIN:VCARD\r\nVERSION:4.0\r\nFN:given\\nname\r\nN:{structured}\r\nEND:VCARD\r\n"),
            );
        }
    }
}

#[test]
fn contact_names_trim_leading_and_trailing_line_breaks() {
    for newline in ["\r", "\n", "\r\n"] {
        for (tag, structured) in [(b"pref", ";;;name;"), (b"fnam", ";name;;;"), (b"lnam", "name;;;;"), (b"suff", ";;;;name")] {
            for value in [format!("{newline}name"), format!("name{newline}"), format!("{newline}name{newline}")] {
                carries(
                    &read(Some(b"QRCA"), vec![(tag, s(&value))]),
                    &format!("BEGIN:VCARD\r\nVERSION:4.0\r\nFN:name\r\nN:{structured}\r\nEND:VCARD\r\n"),
                );
            }
        }
    }
}

#[test]
fn contact_cards() {
    let empty6 = || strs(&[""; 6]);
    let mut phones = [""; 13];
    phones[3] = " +15550100 ";
    let mut addresses = [""; 6];
    addresses[5] = "1 Main St; Unit\\2";
    let card = read(
        Some(b"QRCA"),
        vec![
            (b"pref", s("Dr. ")),
            (b"fnam", s("Ann;B")),
            (b"lnam", s("Lee,C.")),
            (b"suff", s("Jr.")),
            (b"fons", strs(&phones)),
            (b"mail", s(" a@b.example ")),
            (b"webs", s("https://b.example/a b")),
            (b"comp", s("Acme")),
            (b"jobt", s("Boss")),
            (b"bday", s("2000-01-02")),
            (b"poad", empty6()),
            (b"exad", empty6()),
            (b"adds", strs(&addresses)),
            (b"cits", strs(&["", "", "", "", "", "Town"])),
            (b"poss", strs(&["", "", "", "", "", "12345"])),
            (b"regs", strs(&["", "", "", "", "", "CA"])),
            (b"cous", strs(&["", "", "", "", "", "US"])),
            (b"note", s("one\r\ntwo\nthree\r\n")),
            (b"tzon", s("-05:00")),
            (b"uid0", s("u-1")),
            (b"geo0", s("+1;2")),
        ],
    );
    // RFC 6350: vCard 4.0, text values escaped (section 3.4), a typed ADR (sections 5.6 and
    // 6.3.1) and GEO as a `geo` URI (section 6.5.2).
    carries(
        &card,
        "BEGIN:VCARD\r\nVERSION:4.0\r\nFN:Dr. Ann\\;B Lee\\,C. Jr.\r\nN:Lee\\,C.;Ann\\;B;;Dr.;Jr.\r\nTEL:+15550100\r\nEMAIL:a@b.example\r\n\
         URL:https://b.example/a%20b\r\nORG:Acme\r\nTITLE:Boss\r\nADR;TYPE=work:;;1 Main St\\; Unit\\\\2;Town;CA;12345;US\r\nTZ:-05:00\r\n\
         BDAY:20000102\r\nUID;VALUE=text:u-1\r\nGEO:geo:1,2\r\nNOTE:one\\ntwo\\nthree\\n\r\nEND:VCARD\r\n",
    );
    // Every number gets its own TEL line; home and work addresses carry their TYPE, the others none.
    let mut phones = [""; 13];
    phones[3] = "1";
    phones[6] = "2";
    let card = read(
        Some(b"QRCA"),
        vec![
            (b"fnam", s("A")),
            (b"fons", strs(&phones)),
            (b"adds", strs(&["", "", "Post 1", "", "Home 2", "Work 3"])),
            (b"cous", strs(&["Dom", "", "", "", "", ""])),
        ],
    );
    carries(
        &card,
        "BEGIN:VCARD\r\nVERSION:4.0\r\nFN:A\r\nN:;A;;;\r\nTEL:1\r\nTEL:2\r\nADR:;;;;;;Dom\r\nADR:;;Post 1;;;;\r\n\
         ADR;TYPE=home:;;Home 2;;;;\r\nADR;TYPE=work:;;Work 3;;;;\r\nEND:VCARD\r\n",
    );
}

/// A payload of a kind the reader does not know, or an event without an RFC 5545 start, keeps the
/// old fallback, and says why.
#[test]
fn an_unknown_payload_is_the_bounding_ellipse() {
    let no_start = read(Some(b"QREV"), vec![(b"name", s("Meet")), (b"stim", s("2030-01-01")), (b"etim", s("20300102"))]);
    let mut documents = vec![read(Some(b"QRZZ"), vec![]), read(None, vec![]), no_start];
    for start in [
        "",
        "20300230",
        "20300229",
        "19000229",
        "21000229",
        "20300001",
        "20301301",
        "20300100",
        "20300132",
        "20300431",
        "20300101T250000",
        "20300101T240000",
        "20300101T006000",
        "20300101T246060Z",
        "20300101T000061",
        "20300101T000060Z",
        "20300101T095960Z",
        "20300101T235860Z",
        "20300230T090000Z",
        "20300101T090000z",
        "20300101T09x000",
        "20300101T09000",
        "20300101\r\n",
    ] {
        documents.push(read(Some(b"QREV"), vec![(b"stim", s(start)), (b"etim", s("20310101"))]));
    }
    for document in documents {
        unreadable(&document);
    }
}

#[track_caller]
fn unreadable(document: &Document) {
    assert!(document.warnings.iter().any(|w| w.contains("QR code whose content could not be read")), "{:?}", document.warnings);
    let Kind::Shape { path, even_odd, .. } = &document.spreads[0].nodes[0].kind else { panic!("no shape") };
    assert_eq!((path.subpaths.len(), *even_odd), (1, false));
}

#[test]
fn contact_and_event_codes_require_the_complete_text_to_fit() {
    for (class, field, prefix, suffix) in [
        (b"QRCA", b"note", "BEGIN:VCARD\r\nVERSION:4.0\r\nFN:\r\nN:;;;;\r\nNOTE:", "\r\nEND:VCARD\r\n"),
        (b"QREV", b"desc", "BEGIN:VEVENT\r\nDESCRIPTION:", "\r\nDTSTART;VALUE=DATE:20300101\r\nEND:VEVENT\r\n"),
    ] {
        let padding = "x".repeat(2953 - prefix.len() - suffix.len());
        let document = |value: &str| read(Some(class), vec![(field, s(value)), (b"stim", s("20300101"))]);
        carries(&document(&padding), &format!("{prefix}{padding}{suffix}"));
        unreadable(&document(&format!("{padding}x")));
        unreadable(&document(&format!("{};", &padding[..padding.len() - 1])));
        unreadable(&document(&format!("{}\u{e9}", &padding[..padding.len() - 1])));
    }
}

#[test]
fn a_contact_with_a_huge_escaped_note_is_the_bounding_ellipse() {
    unreadable(&read(Some(b"QRCA"), vec![(b"note", s(&";\\\n".repeat(1500)))]));
}

#[test]
fn shared_oversized_contacts_and_events_warn_for_every_shape() {
    for (class, field) in [(b"QRCA", b"note"), (b"QREV", b"desc")] {
        let document = read_shared(Some(class), vec![(field, s(&"x".repeat(7090))), (b"stim", s("20300101"))], 2);
        assert_eq!(document.spreads[0].nodes.len(), 2);
        assert_eq!(document.warnings, ["a QR code whose content could not be read (imported as its bounding ellipse) (2×)"]);
        for node in &document.spreads[0].nodes {
            let Kind::Shape { path, even_odd, .. } = &node.kind else { panic!("no shape") };
            assert_eq!((path.subpaths.len(), *even_odd), (1, false));
        }
    }
}

#[test]
fn shared_events_with_an_invalid_end_warn_for_every_shape() {
    let mut document = read_shared(Some(b"QREV"), vec![(b"stim", s("20300102")), (b"etim", s("20300101"))], 2);
    assert_eq!(document.spreads[0].nodes.len(), 2);
    assert_eq!(document.warnings, ["event QR codes with an invalid end (imported without the end) (2×)"]);
    document.warnings.clear();
    let nodes = std::mem::take(&mut document.spreads[0].nodes);
    for node in nodes {
        document.spreads[0].nodes = vec![node];
        carries(&document, "BEGIN:VEVENT\r\nDTSTART;VALUE=DATE:20300102\r\nEND:VEVENT\r\n");
    }
}

#[test]
fn shared_contacts_with_omitted_properties_warn_for_every_shape() {
    for fields in [vec![(b"geo0", s("91;0"))], vec![(b"lang", s("en\0extra")), (b"note", s("note\0extra"))]] {
        let mut document = read_shared(Some(b"QRCA"), fields, 2);
        assert_eq!(document.spreads[0].nodes.len(), 2);
        assert_eq!(document.warnings, ["contact QR codes with properties that could not be written (imported without them) (2×)"]);
        document.warnings.clear();
        let nodes = std::mem::take(&mut document.spreads[0].nodes);
        for node in nodes {
            document.spreads[0].nodes = vec![node];
            carries(&document, "BEGIN:VCARD\r\nVERSION:4.0\r\nFN:\r\nN:;;;;\r\nEND:VCARD\r\n");
        }
    }
}

#[test]
fn oversized_events_with_an_invalid_end_only_warn_that_the_content_is_unreadable() {
    let document = read(Some(b"QREV"), vec![(b"stim", s("20300102")), (b"etim", s("20300101")), (b"desc", s(&"x".repeat(3000)))]);
    unreadable(&document);
    assert_eq!(document.warnings, ["a QR code whose content could not be read (imported as its bounding ellipse)"]);
}

#[test]
fn oversized_contacts_with_omitted_properties_only_warn_that_the_content_is_unreadable() {
    let document = read(Some(b"QRCA"), vec![(b"geo0", s("91;0")), (b"lang", s("en\0extra")), (b"note", s(&"x".repeat(3000)))]);
    unreadable(&document);
    assert_eq!(document.warnings, ["a QR code whose content could not be read (imported as its bounding ellipse)"]);
}
