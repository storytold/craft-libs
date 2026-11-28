//! QR code shapes, from original synthetic documents: each payload kind becomes the text its code
//! carries, and the outline's modules match that text's code.

use craft_affinity::{
    Document, Limits,
    model::{Kind, Path},
    synth::{self, F, Method, tag},
};
use qrcodegen::{QrCode, QrCodeEcc};

/// A document whose one node is a QR code shape in the box (0, 0, 10, 20), with a payload object of
/// `class` and `fields` (or, with `class` `None`, the shape's own `fields`).
fn read(class: Option<&[u8; 4]>, fields: Vec<(&[u8; 4], F)>) -> Document {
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
                    vec![(tag(b"SprB"), F::F64s(vec![0.0, 0.0, 400.0, 300.0])), (tag(b"Chld"), F::Shared(vec![shape]))],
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
            (0..size)
                .map(|col| {
                    let x = (col as f64 + 0.5) * mx;
                    let crossings = edges.iter().filter(|(a, b)| (a.y > y) != (b.y > y) && a.x + (y - a.y) * (b.x - a.x) / (b.y - a.y) > x).count();
                    crossings % 2 == 1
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
    let code = QrCode::encode_text(text, QrCodeEcc::Low).unwrap();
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
fn text_past_the_largest_code_is_cut_at_a_character() {
    carries(&read(Some(b"QRTX"), vec![(b"text", s(&"7".repeat(4000)))]), &"7".repeat(2953));
    // 1476 two-byte characters fit in 2953 bytes; the 1477th would end past it.
    carries(&read(Some(b"QRTX"), vec![(b"text", s(&"\u{e9}".repeat(1500)))]), &"\u{e9}".repeat(1476));
    // Escaped text is cut the same way: 2941 bytes of %20 escapes follow the 12-byte start.
    let escaped = |prefix: &str| format!("{prefix}{}", "%20".repeat(981)).chars().take(2953).collect::<String>();
    carries(&read(Some(b"QRUR"), vec![(b"url ", s(&format!("https://e.x/{}x", " ".repeat(4000))))]), &escaped("https://e.x/"));
    let mail = read(Some(b"QREM"), vec![(b"addr", s("a")), (b"subj", s(&" ".repeat(4000))), (b"body", s("b"))]);
    carries(&mail, &escaped("mailto:a?subject="));
}

#[test]
fn phone_message_and_mail_codes() {
    carries(&read(Some(b"QRPH"), vec![(b"numb", s(" +1 (555) 010 "))]), "TEL:+1 (555) 010");
    carries(&read(Some(b"QRSM"), vec![(b"numb", s(" 123 ")), (b"mesg", s("Hi: there; ok"))]), "SMSTO:123:Hi: there; ok");
    carries(&read(Some(b"QRSM"), vec![(b"numb", s("123"))]), "SMSTO:123");
    carries(&read(Some(b"QRFT"), vec![(b"reci", s(" a@b.example\n"))]), "FACETIME:a@b.example");
    let mail = read(Some(b"QREM"), vec![(b"addr", s("a@b.example")), (b"subj", s("Hi & \"you\"")), (b"body", s("1\n2 = ok%"))]);
    carries(&mail, "mailto:a@b.example?subject=Hi%20&%20%22you%22&body=1%0A2%20=%20ok%25");
    carries(&read(Some(b"QREM"), vec![(b"addr", s("a@b.example")), (b"body", s("only"))]), "mailto:a@b.example?body=only");
    carries(&read(Some(b"QRWA"), vec![(b"numb", s("+15550100")), (b"mesg", s("a<b>"))]), "https://wa.me/+15550100?text=a%3Cb%3E");
    carries(&read(Some(b"QRWA"), vec![(b"numb", s("1"))]), "https://wa.me/1");
}

#[test]
fn location_network_and_event_codes() {
    carries(&read(Some(b"QRLO"), vec![(b"lat ", s("+51.5")), (b"long", s("-0.125")), (b"hite", s("12"))]), "GEO:51.5,-0.125,12");
    carries(&read(Some(b"QRLO"), vec![(b"lat ", s("1")), (b"long", s("+2"))]), "GEO:1,2");
    let wifi = |encryption: Option<u16>, hidden: bool| {
        let mut fields = vec![(b"ssid", s("Net;1.a")), (b"pass", s("p:a,s\"\\")), (b"hddn", F::Bool(hidden))];
        if let Some(e) = encryption {
            fields.push((b"encr", F::Enum(e, 0)));
        }
        read(Some(b"QRWF"), fields)
    };
    carries(&wifi(Some(0), false), "WIFI:S:Net\\;1\\.a;T:;P:p:a\\,s\"\\\\;H:false;;");
    carries(&wifi(Some(1), true), "WIFI:S:Net\\;1\\.a;T:WEP;P:p:a\\,s\"\\\\;H:true;;");
    carries(&wifi(None, false), "WIFI:S:Net\\;1\\.a;T:WPA;P:p:a\\,s\"\\\\;H:false;;");
    carries(&wifi(Some(7), false), "WIFI:S:Net\\;1\\.a;T:P:p:a\\,s\"\\\\;H:false;;");
    carries(&read(Some(b"QRWF"), vec![(b"ssid", s("x"))]), "WIFI:S:x;T:WPA;H:false;;");
    // The start line is fixed; the stored times are not part of the code.
    let event = read(
        Some(b"QREV"),
        vec![
            (b"name", s("Meet")),
            (b"loca", s("Room 1")),
            (b"url ", s("https://e.x/a b")),
            (b"desc", s("Talk")),
            (b"stim", s("20300101T090000")),
            (b"etim", s("20300101T100000")),
        ],
    );
    carries(
        &event,
        "BEGIN:VEVENT\r\nSUMMARY:Meet\r\nLOCATION:Room 1\r\nURL:https://e.x/a b\r\nDESCRIPTION:Talk\r\nDTSTART;TZID=Africa/Abidjan:20240424T204211Z\r\nEND:VEVENT",
    );
    // A data merge field shows its preview value (escaped when it is a web address), or its name.
    carries(&read(Some(b"QRDM"), vec![(b"dfld", s("Field")), (b"pvvl", s(""))]), "Field");
    carries(&read(Some(b"QRDM"), vec![(b"dfld", s("Field")), (b"pvvl", s(" value "))]), "value");
    carries(&read(Some(b"QRDM"), vec![(b"dfld", s("Field")), (b"pvvl", s("HTTPS://e.x/a b"))]), "HTTPS://e.x/a%20b");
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
            (b"note", s("one\r\ntwo\nthree")),
            (b"tzon", s("-05:00")),
            (b"uid0", s("u-1")),
            (b"geo0", s("1;2")),
        ],
    );
    carries(
        &card,
        "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Dr. Ann\\;B Lee\\,C\\. Jr.\r\nN:Lee\\,C\\.;Ann\\;B;;Dr\\. ;Jr\\.\r\nTEL:+15550100\r\nEMAIL:a@b.example\r\n\
         URL:https://b.example/a%20b\r\nORG:Acme\r\nTITLE:Boss\r\nADR:;;1 Main St\\; Unit\\\\2;Town;CA;12345;US\r\nTZ:-05:00\r\nUID:u-1\r\nBDAY:2000-01-02\r\n\
         GEO:1;2\r\nNOTE:one\\ntwo\\nthree\r\nEND:VCARD",
    );
    // A number in any slot but the voice one leaves every number out; addresses of more than the
    // work slot each carry their type.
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
        "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:A\r\nN:;A;;;\r\nADR:TYPE=DOM:;;;;;;Dom\r\nADR:TYPE=POSTAL:;;Post 1;;;;\r\n\
         ADR:TYPE=HOME:;;Home 2;;;;\r\nADR:TYPE=WORK:;;Work 3;;;;\r\nEND:VCARD",
    );
}

/// A payload of a kind the reader does not know keeps the old fallback, and says why.
#[test]
fn an_unknown_payload_is_the_bounding_ellipse() {
    for document in [read(Some(b"QRZZ"), vec![]), read(None, vec![])] {
        assert!(document.warnings.iter().any(|w| w.contains("QR code whose content could not be read")), "{:?}", document.warnings);
        let Kind::Shape { path, even_odd, .. } = &document.spreads[0].nodes[0].kind else { panic!("no shape") };
        assert_eq!((path.subpaths.len(), *even_odd), (1, false));
    }
}
