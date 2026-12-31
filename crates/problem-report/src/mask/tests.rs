use super::{Masks, TextKind};

/// The masks of an app on the computer of a made-up person.
fn masks(home: &str) -> Masks {
    Masks::new()
        .home(home)
        .user("Ann Example")
        .computer("Anns-Studio.fritz.box")
        .own_name("vectorcraft")
        .host("craft.example")
        .device_after("pen found (")
        .keep_quoted(["file.save", "Save As\u{2026}"])
}

fn unix(line: &str) -> String {
    masks("/Users/ann").mask(line, TextKind::Message).as_str().to_owned()
}

fn windows(line: &str) -> String {
    masks(r"C:\Users\ann").mask(line, TextKind::Message).as_str().to_owned()
}

/// Checks each line, and that masking the result once more changes nothing.
fn check(mask: fn(&str) -> String, table: &[(&str, &str)]) {
    for (line, want) in table {
        assert_eq!(mask(line), *want, "{line}");
        assert_eq!(mask(want), *want, "masked twice: {line}");
    }
}

#[test]
fn log_lines_of_macos_and_linux() {
    check(
        unix,
        &[
            // The home folder, folders below it and on other disks.
            ("log file /Users/ann/Library/Logs/VectorCraft/vectorcraft.log", "log file ~/Library/Logs/VectorCraft/vectorcraft.log"),
            ("/USERS/Ann/Documents: denied", "~/Documents: denied"),
            ("could not write /Users/ann/Harbor Hotel/menu.ai: denied", "could not write ~/<folder>/<file>.ai: denied"),
            ("cannot open /Volumes/Big Client Job", "cannot open /Volumes/<folder>"),
            ("moved /Users/ann/a b/one to /tmp/two: ok", "moved ~/<folder>/<folder> /tmp/<folder>: ok"),
            ("/System/Volumes/Data/Users/ann/Desktop/x.png", "~/Desktop/<file>.png"),
            ("read /Users/ann (os error 13)", "read ~ (os error 13)"),
            // Only whole folder names: these are other people.
            ("/Users/annabel/Documents/x.ai", "/Users/<folder>/Documents/<file>.ai"),
            ("/Users/ann smith/x.ai", "/Users/<folder>/<file>.ai"),
            ("/Users/ann.old/x.ai", "/Users/<folder>/<file>.ai"),
            // Files of the system stay.
            ("loaded /usr/lib/x86_64-linux-gnu/libvulkan.so.1 in 3 ms", "loaded /usr/lib/x86_64-linux-gnu/libvulkan.so.1 in 3 ms"),
            ("skipped /Library/Fonts/Client Font.otf: no name table", "skipped /Library/Fonts/<file>.otf: no name table"),
            // `file:` addresses.
            ("did not open file:///Users/ann/Harbor%20Hotel/menu%20one.pdf", "did not open file://~/<folder>/<file>.pdf"),
            ("did not open file:///%55sers/ann/Documents/x.pdf now", "did not open file://~/Documents/<file>.pdf now"),
            // A desktop portal.
            ("opened /run/user/1000/doc/4f1c9e2b/menu.ai", "opened /run/user/<id>/doc/<id>/<file>.ai"),
            // Relative paths.
            ("linked ../Harbor/logo.svg", "linked ../<folder>/<file>.svg"),
            ("linked Harbor/logo.svg", "linked <folder>/<file>.svg"),
        ],
    );
}

#[test]
fn log_lines_of_windows() {
    check(
        windows,
        &[
            (r"could not write C:\Users\ann\Harbor Hotel\menu.ai: denied", r"could not write ~\<folder>\<file>.ai: denied"),
            (r"c:/users/ANN/Documents/menu.ai", "~/Documents/<file>.ai"),
            (r#"path: "C:\\Users\\ann\\x.jpg""#, r#"path: "~\\<file>.jpg""#),
            ("file:///C:/Users/ann/Harbor%20Hotel/x.ai", "file://~/<folder>/<file>.ai"),
            (r"\\?\C:\Users\ann\Desktop\x.ai", r"~\Desktop\<file>.ai"),
            (r"D:\Clients\Harbor\x.ai", r"D:\<folder>\<folder>\<file>.ai"),
            (r"\\nas\Clients\x.ai", r"\\<folder>\<folder>\<file>.ai"),
            (r"C:\Program Files\VectorCraft\vectorcraft.exe started", r"C:\Program Files\VectorCraft\vectorcraft.exe started"),
            (r"C:\Users\annabel\x.ai", r"C:\Users\<folder>\<file>.ai"),
        ],
    );
}

#[test]
fn file_names_without_a_path() {
    check(
        unix,
        &[
            ("sidecar IMG_0001.xmp kept", "sidecar <file>.xmp kept"),
            ("(DSC_1.NEF)", "(<file>.NEF)"),
            ("file=O'Brien.ai, Harbor.ai", "file=<file>.ai, <file>.ai"),
            ("\u{5199}\u{771f}/\u{685c}.jpg", "<folder>/<file>.jpg"),
            ("icon@2x.png", "<file>.png"),
            ("Harbor.ai.bak", "<file>.ai.bak"),
            // No names.
            ("formats .ai and .svg, 1.5 s, settings.json, image/png", "formats .ai and .svg, 1.5 s, settings.json, image/png"),
        ],
    );
}

#[test]
fn people_computers_and_addresses() {
    check(
        unix,
        &[
            ("Ann Example (ann) on ANNS-STUDIO", "<user> (<user>) on <computer>"),
            ("an annex", "an annex"),
            ("GET https://ann:pw@files.example.org:8080/harbor?id=7 failed", "GET https://<host>/\u{2026} failed"),
            ("https://github.com/ann/harbor/issues/4.", "https://github.com/\u{2026}."),
            ("https://craft.example", "https://craft.example"),
            ("picture data:image/png;base64,iVBORw0KGgo= refused", "picture data:<data> refused"),
            ("sent to ann@studio.example, 192.168.1.20:445 and nas.local", "sent to <email>, <address>:445 and <address>"),
            ("from fe80::1c2b:3d4e", "from <address>"),
            // Versions and code are no addresses.
            ("driver 10.18.10.3, 127.0.0.1, 12:30:45, f32::add", "driver 10.18.10.3, 127.0.0.1, 12:30:45, f32::add"),
        ],
    );
}

#[test]
fn keys_and_tokens() {
    check(
        unix,
        &[
            ("password=hunter2 user", "password=<secret> user"),
            ("password\t =\t hunter2 user", "password\t =\t <secret> user"),
            ("Authorization \t:\t Bearer abc def", "Authorization \t:\t <secret>"),
            ("password\t\n= hunter2\npassword:\t\nnext line", "password\t\n= hunter2\npassword:\t\nnext line"),
            ("Authorization: Bearer abc def", "Authorization: <secret>"),
            ("accessToken: \"a1b2c3d4e5f6a7b8c9\"", "accessToken: \"<secret>\""),
            ("using ghp_0123456789abcdefghijABCDEFGHIJ", "using <secret>"),
            ("ghp_0123456789abcdefghijABCDEFGHIJ", "<secret>"),
            (concat!("-----BEGIN ", "PRIVATE KEY-----\nMIIabc\n-----END ", "PRIVATE KEY-----\nnext"), "<secret>\nnext"),
            ("token found: yes, key Backspace", "token found: yes, key Backspace"),
            // An address with a key in it goes on after the key.
            ("GET https://example.org/x?token=a1b2c3d4e5f6a7b8c9&file=Harbor", "GET https://<host>/\u{2026}"),
        ],
    );
    let typed = masks("/Users/ann").mask("my password: \"harbor hotel 7\" fails", TextKind::Typed);
    assert_eq!(typed.as_str(), "my password: \"<secret>\" fails");
    let typed = masks("/Users/ann").mask(r#"my password: "harbor\" hotel 7" fails"#, TextKind::Typed);
    assert_eq!(typed.as_str(), "my password: \"<secret>\" fails", "a quote inside the password");
}

#[test]
fn a_credential_label_hides_even_a_short_value() {
    let masks = Masks::new();
    for label in [
        "api_key",
        "apiKey",
        "API-KEY",
        "access_token",
        "accessToken",
        "refresh_token",
        "auth_token",
        "client_secret",
        "private_key",
        "secret_key",
        "session_token",
        "signingKey",
        "OPENAI_API_KEY",
    ] {
        let text = format!(r#""{label}": "two words" {label}=7"#);
        let expected = format!(r#""{label}": "<secret>" {label}=<secret>"#);
        let masked = masks.mask(&text, TextKind::Typed);
        assert_eq!(masked.as_str(), expected);
        assert_eq!(masks.mask(masked.as_str(), TextKind::Typed).as_str(), expected);
    }
    let text = "api_key=\"\" mode=debug session_token=`two words`";
    assert_eq!(masks.mask(text, TextKind::Typed).as_str(), "api_key=\"\" mode=debug session_token=`<secret>`");
    check(unix, &[("key: Backspace, token: ready", "key: Backspace, token: ready"), ("key: abcdefgh12345678", "key: <secret>")]);
}

#[test]
fn quoted_credentials_keep_the_fields_after_them() {
    let masks = Masks::new();
    for (text, expected) in [
        ("password=\"two\nlines\" mode=debug", "password=\"<secret>\" mode=debug"),
        ("password=\u{201c}two\nlines\u{201d} mode=debug", "password=\u{201c}<secret>\u{201d} mode=debug"),
        ("token=\"abcdefgh12345678\nmore\" mode=debug", "token=\"<secret>\" mode=debug"),
        ("api_key=`two\nlines` mode=debug", "api_key=`<secret>` mode=debug"),
        ("Authorization: \"Bearer abc def\" mode=debug", "Authorization: \"<secret>\" mode=debug"),
        ("Cookie: 'id=123; next=456' mode=debug", "Cookie: '<secret>' mode=debug"),
        ("password=\"one line\nmode=debug", "password=\"<secret>\nmode=debug"),
        (
            "2026-12-30T10:00:00.000Z password=\"one line\ncontinuation\n2026-12-30T10:01:00.000Z \"done\"",
            "2026-12-30T10:00:00.000Z password=\"<secret>\ncontinuation\n2026-12-30T10:01:00.000Z \"done\"",
        ),
    ] {
        let masked = masks.mask(text, TextKind::Typed);
        assert_eq!(masked.as_str(), expected);
        assert_eq!(masks.mask(masked.as_str(), TextKind::Typed).as_str(), expected);
    }
}

#[test]
fn quotes_in_messages() {
    check(
        unix,
        &[
            ("layer \"Harbor Hotel\" is locked", "layer \"\u{2026}\" is locked"),
            ("\u{201c}Harbor\u{201d} and 'Hotel' and `Bar`", "\u{201c}\u{2026}\u{201d} and '\u{2026}' and `\u{2026}`"),
            ("\"file.save\" and \"Save As\u{2026}\" failed", "\"file.save\" and \"Save As\u{2026}\" failed"),
            ("couldn't open it, can't go on", "couldn't open it, can't go on"),
            // The quote that ends the text is missing.
            ("name \"Harbor Ho", "name \"\u{2026}"),
            // A name with a line break, and the next record of the log.
            ("a \"Harbor\nHotel\" b \"Bar\" c", "a \"\u{2026}"),
            ("a \"Harbor\n2026-12-30T10:00:00.000Z \"x\" b", "a \"\u{2026}\n2026-12-30T10:00:00.000Z \"\u{2026}\" b"),
            (
                "2026-12-30T10:00:00.000Z name \"Harbor\nHotel\n2026-12-30T10:01:00.000Z done",
                "2026-12-30T10:00:00.000Z name \"\u{2026}\n2026-12-30T10:01:00.000Z done",
            ),
            (
                "2026-12-30T10:00:00.000Z name \"Harbor\n2026-Q4 Client Plan\"\n2026-12-30T10:01:00.000Z done",
                "2026-12-30T10:00:00.000Z name \"\u{2026}\n2026-12-30T10:01:00.000Z done",
            ),
            ("2026-12-30T10:00:00.000Z name \"Harbor\nHotel", "2026-12-30T10:00:00.000Z name \"\u{2026}"),
            ("name \"Harbor\nHotel", "name \"\u{2026}\nHotel"),
        ],
    );
    // What a person writes keeps its quotes.
    let typed = masks("/Users/ann").mask("I clicked \"Outline\" in ~/Harbor/x.ai", TextKind::Typed);
    assert_eq!(typed.as_str(), "I clicked \"Outline\" in ~/<folder>/<file>.ai");
}

#[test]
fn many_unclosed_curly_quotes_each_stop_at_their_line_end() {
    let input = "name \u{201c}private\n".repeat(50_000);
    let expected = "name \u{201c}\u{2026}\n".repeat(50_000);
    let masks = Masks::new();
    let masked = masks.mask(&input, TextKind::Message);
    assert!(masked.as_str() == expected);
    assert!(masks.mask(masked.as_str(), TextKind::Message).as_str() == expected);
}

#[test]
fn panics_and_backtraces() {
    check(
        unix,
        &[
            (
                "called `Result::unwrap()` on an `Err` value: Os { message: \"No such file\" } for /Users/ann/Harbor",
                "called `Result::unwrap()` on an `Err` value: Os { message: \"\u{2026}\" } for ~/<folder>",
            ),
            ("  at /Users/builder/My Work/craft/crates/ui/src/a.rs:12:3", "  at crates/ui/src/a.rs:12:3"),
            ("  at /home/b/.cargo/registry/src/index-6f17/egui-0.35.0/src/ui.rs:7:1", "  at egui-0.35.0/src/ui.rs:7:1"),
            ("  at /rustc/90b35a62/library/std/src/panicking.rs:1:1", "  at library/std/src/panicking.rs:1:1"),
            // A source file that the person opened.
            ("cannot open /Users/ann/work/src/harbor.rs", "cannot open ~/<folder>/<folder>/<file>.rs"),
            // A crash report of macOS.
            ("Path: /Applications/VectorCraft.app/Contents/MacOS/vectorcraft", "Path: /Applications/VectorCraft.app/Contents/MacOS/vectorcraft"),
        ],
    );
    assert_eq!(windows(r"at D:\a\craft\crates\ui\src\a.rs:12"), r"at crates\ui\src\a.rs:12");
}

#[test]
fn frames_keep_their_source_after_other_paths_and_many_rust_names() {
    let names = "file.rs ".repeat(25_000);
    assert_eq!(names.len(), 200_000);
    let input = format!("/tmp/x.rs {names}at /home/builder/crates/ui/src/frame.rs:17:2");
    let expected = format!("/tmp/<file>.rs {names}at crates/ui/src/frame.rs:17:2");
    check(unix, &[(&input, &expected)]);
}

#[test]
fn a_long_line_of_relative_paths_keeps_source_frames() {
    let ordinary = "local/src/item.rs:7 ".repeat(10_000);
    assert_eq!(ordinary.len(), 200_000);
    let input = format!("{ordinary}at crates/ui/src/frame.rs:17:2");
    let expected = format!("{}at crates/ui/src/frame.rs:17:2", "<path> ".repeat(10_000));
    let masks = Masks::new();
    let masked = masks.mask(&input, TextKind::EarlierLog);
    assert_eq!(masked.as_str(), expected);
    assert_eq!(masks.mask(masked.as_str(), TextKind::EarlierLog).as_str(), expected);
}

#[test]
fn many_short_masks_fit_on_one_line() {
    let fixture = "api_key=7 \"X\" pen found (X) /Users/ann, /tmp/x.rs driver 1.2.3.4 host 10.0.0.5 ";
    let expected = "api_key=<secret> \"\u{2026}\" pen found (<device>) ~, /tmp/<file>.rs driver 1.2.3.4 host <address> ";
    let input = fixture.repeat(200_000 / fixture.len()) + &"!".repeat(200_000 % fixture.len());
    let expected = expected.repeat(200_000 / fixture.len()) + &"!".repeat(200_000 % fixture.len());
    check(unix, &[(&input, &expected)]);
}

#[test]
fn long_runs_end_before_the_next_mask() {
    let cases = [("data:a:", " data:text/plain,private", " data:<data>"), ("key=", " api_key=7", " api_key=<secret>"), ("(", "x.ai", "<file>.ai")];
    for (unit, end, masked) in cases {
        let room = 200_000 - end.len();
        let prefix = unit.repeat(room / unit.len()) + &" ".repeat(room % unit.len());
        let input = format!("{prefix}{end}");
        assert_eq!(input.len(), 200_000);
        check(unix, &[(&input, &format!("{prefix}{masked}"))]);
    }
    let start = "/Library/Fonts/";
    let end = "Font.otf";
    let middle = " ".repeat(200_000 - start.len() - end.len());
    check(unix, &[(&format!("{start}{middle}{end}"), "/Library/Fonts/<file>.otf")]);
}

#[test]
fn a_device_stays_only_with_its_makers_name() {
    check(
        unix,
        &[
            ("pen found (Ann's Pencil (2)), tilt", "pen found (<device>), tilt"),
            ("pen found (Wacom Intuos Pro M)", "pen found (Wacom Intuos Pro M)"),
            ("pen found (Wacomania)", "pen found (<device>)"),
        ],
    );
    let masks = Masks::new().device("Harbor Pen").device("HUION H610");
    assert_eq!(masks.mask("Harbor Pen, HUION H610", TextKind::Message).as_str(), "<device>, HUION H610");
}

#[test]
fn the_log_of_an_earlier_run_keeps_source_locations_and_builtin_quoted_words() {
    let mask = |line: &str| masks("/Users/ann").mask(line, TextKind::EarlierLog).as_str().to_owned();
    assert_eq!(mask("saved ~/Documents/x.ai in 3 ms"), "saved <path> in 3 ms");
    assert_eq!(mask("read /opt/tool/Harbor: denied"), "read <path>: denied");
    assert_eq!(mask("read file:///Users/ann/x.ai"), "read <path>");
    assert_eq!(mask("read projects/harbor: denied"), "read <path>: denied");
    let kept = "at crates/ui/src/a.rs:12:3 image/png 16/9 https://<host>/\u{2026}";
    assert_eq!(mask(kept), kept);
    assert_eq!(mask("called \"Option::unwrap()\" on \"None\""), "called \"Option::unwrap()\" on \"None\"");
    assert_eq!(mask("command \"file.save\" failed"), "command \"\u{2026}\" failed");
    assert_eq!(mask("read <path>: \"\u{2026}\""), "read <path>: \"\u{2026}\"");
}

#[test]
fn a_registered_name_does_not_replace_a_known_file_extension() {
    let masks = Masks::new().name("pdf");
    let text = masks.mask("Draft.pdf Draft.PDF layer pdf", TextKind::Message);
    assert_eq!(text.as_str(), "<file>.pdf <file>.PDF layer <name>");
    assert_eq!(masks.mask(text.as_str(), TextKind::Message).as_str(), text.as_str());
    let masks = masks.name("Draft.pdf");
    let text = masks.mask("Draft.pdf", TextKind::Message);
    assert_eq!(text.as_str(), "<name>.pdf");
    assert_eq!(masks.mask(text.as_str(), TextKind::Message).as_str(), text.as_str());
}

#[test]
fn extensions_use_the_readable_part_of_the_last_component() {
    let masks = Masks::new().extension(".MY-FORMAT").extension("tar.bndl");
    let text = masks.mask("Draft.my-format Archive.tar.bndl", TextKind::Message);
    assert_eq!(text.as_str(), "<file>.my-format <file>.bndl");
    assert_eq!(masks.mask(text.as_str(), TextKind::Message).as_str(), text.as_str());
}

#[test]
fn names_that_the_app_knows() {
    let masks = Masks::new().home("/Users/ann").names(["Harbor Hotel", "Harbor", "menu one.ai", "Jos\u{e9}", "\u{5199}\u{771f}", "A", "12", "file"]);
    let mask = |line: &str| masks.mask(line, TextKind::Message).as_str().to_owned();
    assert_eq!(mask("HARBOR HOTEL, harbor, harbors"), "<name>, <name>, harbors", "the longest name first, and only whole words");
    assert_eq!(mask("opened menu one.ai from menu one"), "opened <name>.ai from <name>");
    assert_eq!(mask("/Users/ann/Documents/menu one.ai"), "~/Documents/<name>.ai");
    // The accent as a character of its own, and a script without spaces.
    assert_eq!(mask("Jose\u{301} \u{5199}\u{771f}\u{3092}"), "<name> <name>\u{3092}");
    assert_eq!(mask("A 12"), "A 12", "too short to be a name in a text");
    let once = mask("a file in /tmp/x.ai");
    assert_eq!((once.as_str(), mask(&once)), ("a <name> in /tmp/<file>.ai", once.clone()), "a layer can have the name of a mark");
}

#[test]
fn a_picked_word_goes_everywhere() {
    let masks = Masks::new().home("/Users/ann").hide("Hotel\n  one ").hide("Documents/<fi");
    let text = masks.mask("hotels, someone, ~/Documents/x.ai", TextKind::Message);
    assert_eq!(text.as_str(), "<hidden>s, some<hidden>, ~/<hidden>.ai");
    assert_eq!(masks.mask_own_words("Hotel list").as_str(), "<hidden> list");
}

#[test]
fn hiding_a_label_still_hides_its_value() {
    let base = masks("/Users/ann");
    for (picked, input, expected) in [
        ("password", "password=hunter2", "<hidden>=<secret>"),
        ("pen found", "pen found (Harbor Pencil)", "<hidden> (<device>)"),
        ("\"", "name \"Harbor Hotel\"", "name <hidden>\u{2026}<hidden>"),
        ("https", "GET https://secret.example/harbor", "GET <hidden>"),
        ("at", "at /Users/builder/Work/craft/crates/ui/src/a.rs:12:3", "<hidden> cr<hidden>es/ui/src/a.rs:12:3"),
    ] {
        let masks = base.clone().hide(picked);
        let text = masks.mask(input, TextKind::Message);
        assert_eq!(text.as_str(), expected, "{input}");
        assert_eq!(masks.mask(text.as_str(), TextKind::Message).as_str(), expected);
    }
}

#[test]
fn a_picked_phrase_covers_both_sides_of_a_mask() {
    let masks = Masks::new().name("Harbor").hide("before Harbor after").hide("Documents/<fi");
    for (input, expected) in [("one before Harbor after two", "one <hidden> two"), ("~/Documents/<file>.ai", "~/<hidden>.ai")] {
        let text = masks.mask(input, TextKind::Message);
        assert_eq!(text.as_str(), expected);
        assert_eq!(text.masked().iter().filter_map(|range| text.as_str().get(range.clone())).collect::<Vec<_>>(), ["<hidden>"]);
        assert_eq!(masks.mask(text.as_str(), TextKind::Message).as_str(), expected);
    }
}

#[test]
fn a_pick_can_expose_a_name_boundary() {
    let masks = Masks::new().name("Harbor").hide("before");
    let text = masks.mask("beforeHarbor", TextKind::Message);
    assert_eq!(text.as_str(), "<hidden><name>");
    assert_eq!(masks.mask(text.as_str(), TextKind::Message).as_str(), text.as_str());
}

#[test]
fn control_characters_are_written_out() {
    let text = Masks::new().mask("a\u{1b}[31m\r\nb\u{202e}c\rd", TextKind::Message);
    assert_eq!(text.as_str(), "a\\u{1b}[31m\nb\\u{202e}c\nd");
}

#[test]
fn masked_places_are_marked() {
    let text = masks("/Users/ann").mask("read /Users/ann/Harbor/x.ai for \"Bar\"", TextKind::Message);
    let marked: Vec<&str> = text.masked().iter().map(|range| &text.as_str()[range.clone()]).collect();
    assert_eq!(marked, ["~", "<folder>", "<file>", "\u{2026}"]);
}

#[test]
fn a_shared_account_and_the_root_folder_are_no_names() {
    let masks = Masks::new().home("/").home("/root").user("user").computer("localhost");
    assert_eq!(masks.mask("user at /root/x.ai on localhost, a/b", TextKind::Message).as_str(), "user at ~/<file>.ai on localhost, a/b");
}
