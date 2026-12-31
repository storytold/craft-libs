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
fn a_key_without_its_last_line_is_hidden_with_its_headers() {
    let begin = concat!("-----BEGIN ", "RSA PRIVATE KEY-----");
    for (after, want) in [
        ("QUJDREVGR0g=\nnext log event", "<secret>\nnext log event"),
        ("Proc-Type: 4,ENCRYPTED\nDEK-Info: AES-256-CBC,0123\n\nQUJD\nREVG=\nnext log event", "<secret>\nnext log event"),
        ("Proc-Type: 4,ENCRYPTED\r\nDEK-Info: AES-256-CBC,0123\r\n\r\nQUJD\r\nnext log event", "<secret>\nnext log event"),
        // A header that goes on in the next line, also when that line reads like data.
        ("Comment: made by\n  a tool, twice\nDEK-Info:\n\tABCDEF\n\nQUJD\nnext log event", "<secret>\nnext log event"),
        // Other headers, no empty line after them, and an empty line without headers.
        ("Version: 2\nQUJD\nnext log event", "<secret>\nnext log event"),
        ("\nQUJD\n\nnext log event", "<secret>\n\nnext log event"),
        // A block that is indented as a whole.
        ("  DEK-Info: AES-256-CBC,0123\n  \n  QUJD\nnext log event", "<secret>\nnext log event"),
        ("  Version: 2\n  QUJD\nnext log event", "<secret>\nnext log event"),
        ("  Version: 2\n  QUJD\n  next log event", "<secret>\n  next log event"),
        ("Version: 2\n  QUJD\n  next log event\nReady", "<secret>\n  next log event\nReady"),
        ("Version: 2\n  QUJD\nREVG\nnext log event", "<secret>\nnext log event"),
        ("Comment: a\n  tool\n  made, twice\n\nQUJD\nnext log event", "<secret>\nnext log event"),
        // The text ends in the data.
        ("Version: 2\n\nQUJD", "<secret>"),
        // No data follows: these lines are the log's own.
        ("warning: no key\n\nnext log event", "<secret>\nwarning: no key\n\nnext log event"),
        ("12:30: no key\nQUJD", "<secret>\n12:30: no key\nQUJD"),
        // The next key is no header of this one.
        (concat!("Version: 2\n  -----BEGIN ", "PRIVATE KEY-----\n\nQUJD"), "<secret>\nVersion: 2\n  <secret>"),
    ] {
        let line = format!("{begin}\n{after}");
        for kind in [TextKind::Message, TextKind::EarlierLog, TextKind::Typed] {
            let masks = masks("/Users/ann");
            assert_eq!(masks.mask(&line, kind).as_str(), want, "{kind:?}: {after}");
            assert_eq!(masks.mask(want, kind).as_str(), want, "{kind:?}, masked twice: {after}");
        }
    }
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
fn a_secret_of_several_words_is_hidden_up_to_the_next_field() {
    check_both(&[
        ("passphrase: correct horse battery staple", "passphrase: <secret>"),
        ("passphrase=correct horse battery staple", "passphrase=<secret>"),
        ("password: correct horse, battery & staple\nnext line", "password: <secret>\nnext line"),
        ("client_secret: two words mode=debug user: 7", "client_secret: <secret> mode=debug user: 7"),
        ("password: one two mode: debug", "password: <secret> mode: debug"),
        ("password=hunter2 mode=debug api_key=7 user", "password=<secret> mode=debug api_key=<secret> user"),
        ("password: \t", "password: \t"),
        // The key of the next field can be hidden too.
        ("passphrase: one two ann: 7", "passphrase: <secret> <user>: 7"),
        // Signs that are no field: encoded data, a time and an address.
        ("password: one Zm9vYg== two Zm9v= three", "password: <secret>"),
        ("password: one 12:30 https://a b:c", "password: <secret>"),
    ]);
}

#[test]
fn a_credential_goes_with_its_authentication_scheme() {
    check_both(&[
        ("access_token: Bearer opaque", "access_token: <secret>"),
        ("access_token=Bearer opaque mode=debug", "access_token=<secret> mode=debug"),
        ("access_token=Bearer opaque user", "access_token=<secret> user"),
        ("api_key=BASIC \t YTpi user", "api_key=<secret> user"),
        ("api_key=Bearer 'two words' mode=debug", "api_key=<secret> mode=debug"),
        ("api_key=Digest user=7, response=8", "api_key=<secret>"),
        ("api_key: Digest user=7, response=8", "api_key: <secret>"),
        // The scheme makes the word a credential after a key that alone does not.
        ("auth: Bearer opaque user", "auth: <secret> user"),
        ("token=Basic YTpi user", "token=<secret> user"),
        ("session: token expired, auth: basic", "session: token expired, auth: basic"),
        // A scheme's name alone is the value.
        ("password=token mode=debug", "password=<secret> mode=debug"),
        ("password=basic", "password=<secret>"),
        // The next key names a secret of its own, also with spaces before its sign.
        ("password=token api_key = hunter2 user", "password=<secret> api_key = <secret> user"),
        ("password=token api_key= hunter2 user", "password=<secret> api_key= <secret> user"),
        ("password= api_key = hunter2 user", "password= api_key = <secret> user"),
        ("password=password : login rejected", "password=<secret> : login rejected"),
        // A mark that was in the line before is no end of a value that takes the whole line.
        ("Cookie: <secret> id=7", "Cookie: <secret>"),
        ("Authorization: <secret> two words", "Authorization: <secret>"),
    ]);
}

#[test]
fn many_fields_with_secrets_fit_on_one_line() {
    let field = "password: a b mode: 1 ";
    let count = 200_000 / field.len();
    let masks = Masks::new();
    let text = masks.mask(&field.repeat(count), TextKind::Typed);
    assert!(text.as_str() == "password: <secret> mode: 1 ".repeat(count));
    assert!(masks.mask(text.as_str(), TextKind::Typed).as_str() == text.as_str());
}

#[test]
fn quotes_in_and_around_a_secret_without_quotes_of_its_own() {
    let masks = Masks::new();
    for (line, want) in [
        // The quote is a part of the value.
        ("password=it's mode=debug", "password=<secret> mode=debug"),
        ("password=p\"@ss mode=debug", "password=<secret> mode=debug"),
        ("passphrase: say \"mode=x\" to dogs' friends mode=debug", "passphrase: <secret> mode=debug"),
        ("api_key=Bearer 'two mode=x words' failed", "api_key=<secret> failed"),
        ("api_key=Bearer 'it's mode=x' mode=debug", "api_key=<secret> mode=debug"),
        ("api_key=Bearer \u{201c}two mode=x words\u{201d} mode=debug", "api_key=<secret> mode=debug"),
        (r#"api_key=Bearer \"two mode=x words\" mode=debug"#, "api_key=<secret> mode=debug"),
        // An ampersand is a part of the value, unless a field follows it.
        ("passphrase=salt & pepper&more&mode=debug", "passphrase=<secret>&mode=debug"),
        // The value only starts like a mark.
        ("password=<secret>,hunter2 mode=debug", "password=<secret> mode=debug"),
        // The quote closes the text around the field.
        ("\"password=hunter2\" failed", "\"password=<secret>\" failed"),
        ("\"passphrase: two words\" failed", "\"passphrase: <secret>\" failed"),
        (r#"\"passphrase: two words\" failed"#, r#"\"passphrase: <secret>\" failed"#),
        // Fields with quoted keys.
        (r#"{"api_key": 7, "mode": "debug"}"#, r#"{"api_key": <secret> "mode": "debug"}"#),
        (r#"{"api_key":7,"mode":"debug"}"#, r#"{"api_key":<secret>"mode":"debug"}"#),
        (r#"{\"api_key\": 7, \"mode\": 1}"#, r#"{\"api_key\": <secret> \"mode\": 1}"#),
        ("{'api_key': 7, 'mode': 1}", "{'api_key': <secret> 'mode': 1}"),
    ] {
        assert_eq!(masks.mask(line, TextKind::Typed).as_str(), want, "{line}");
        assert_eq!(masks.mask(want, TextKind::Typed).as_str(), want, "masked twice: {line}");
    }
}

#[test]
fn a_private_key_after_its_name_is_hidden_with_its_data() {
    let begin = concat!("-----BEGIN ", "PRIVATE KEY-----");
    let end = concat!("-----END ", "PRIVATE KEY-----");
    for (line, want) in [
        (format!("private_key: {begin}\nQUJD\n{end}\nnext"), "private_key: <secret>\nnext"),
        (format!("private_key={begin}\nQUJD\nnext line"), "private_key=<secret>\nnext line"),
        (format!("private_key: \"{begin}\nQUJD\nnext line"), "private_key: \"<secret>\nnext line"),
        (format!("Authorization: one {begin}\nQUJD\nnext line"), "Authorization: <secret> <secret>\nnext line"),
    ] {
        assert_eq!(Masks::new().mask(&line, TextKind::Typed).as_str(), want, "{line}");
        assert_eq!(Masks::new().mask(want, TextKind::Typed).as_str(), want, "masked twice: {line}");
    }
}

#[test]
fn a_hidden_name_is_no_version_word() {
    let masks = Masks::new().home("/Users/ann").names(["Build", "Release Plan", "driver.ai"]).computer("sdk").device("Runtime");
    for (line, want) in [
        ("Build 10.0.0.5", "<name> <address>"),
        ("Release Plan 10.0.0.5", "<name> <address>"),
        ("sdk 10.0.0.5, Runtime 10.0.0.6", "<computer> <address>, <device> <address>"),
        // The name of a file goes the same way.
        ("driver.ai 10.0.0.5", "<name>.ai <address>"),
        ("version.svg 10.0.0.5", "<file>.svg <address>"),
        ("version Build 10.0.0.5", "version <name> 10.0.0.5"),
        ("version 10.0.0.5", "version 10.0.0.5"),
    ] {
        for kind in [TextKind::Message, TextKind::EarlierLog, TextKind::Typed] {
            assert_eq!(masks.mask(line, kind).as_str(), want, "{kind:?}: {line}");
            assert_eq!(masks.mask(want, kind).as_str(), want, "{kind:?}, masked twice: {line}");
        }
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

/// Checks each line as a message and as what a person typed, and that masking the result once more changes nothing.
fn check_both(table: &[(&str, &str)]) {
    for kind in [TextKind::Message, TextKind::Typed] {
        for (line, want) in table {
            let masks = masks("/Users/ann");
            assert_eq!(masks.mask(line, kind).as_str(), *want, "{kind:?}: {line}");
            assert_eq!(masks.mask(want, kind).as_str(), *want, "{kind:?}, masked twice: {line}");
        }
    }
}

#[test]
fn a_quoted_file_name_is_one_name_with_extensions_inside() {
    let masks = Masks::new();
    for (line, want) in [
        ("\"Client.ai Private Plan.pdf\"", "\"<file>.pdf\""),
        ("'Client.ai Private.svg Plan.pdf' is open", "'<file>.pdf' is open"),
        // A quote in the name. Its backslash reads as the end of a folder.
        ("\"Client.ai Private\\\" Plan.pdf\"", "\"<folder>\\<file>.pdf\""),
        // A name after it that is hidden already.
        ("\"Client.ai and /tmp/Plan.pdf\"", "\"<file>.ai and /tmp/<file>.pdf\""),
        // Two names in quotes of their own, and a quote that does not close.
        ("\"a.ai\" and \"b.pdf\"", "\"<file>.ai\" and \"<file>.pdf\""),
        ("\"a.ai was here before b.pdf", "\"<file>.ai was here before <file>.pdf"),
    ] {
        let masked = masks.mask(line, TextKind::Typed);
        assert_eq!(masked.as_str(), want);
        assert_eq!(masks.mask(want, TextKind::Typed).as_str(), want, "masked twice: {line}");
    }
}

#[test]
fn every_address_of_a_word_is_hidden() {
    check_both(&[
        ("resolved nas.local:10.0.0.2", "resolved <address>:<address>"),
        ("neighbor 10.0.0.1:aa:bb:cc:dd:ee:ff", "neighbor <address>:<address>"),
        // With an IPv4 address at its end, this reads as one IPv6 address.
        ("neighbor aa:bb:cc:dd:ee:ff:10.0.0.1", "neighbor <address>"),
        ("neighbor aa:bb:cc:dd:ee:ff:nas.lan", "neighbor <address>:<address>"),
        ("neighbor aa-bb-cc-dd-ee-ff:nas.lan:445", "neighbor <address>:<address>:445"),
        ("hwaddr:aa:bb:cc:dd:ee:ff.", "hwaddr:<address>."),
        ("from aa:bb:cc:dd:ee:ff:1234:5678", "from <address>"),
        ("key aa:bb:cc:dd:ee:ff:00:11:22:33", "key <address>"),
        ("nas.local:fe80::1c2b:3d4e", "<address>:<address>"),
        ("fe80::1c2b:3d4e:nas.local", "<address>:<address>"),
        ("fe80::1c2b:3d4e%eth0:10.0.0.2", "<address>%eth0:<address>"),
        ("ann@studio.example:10.0.0.2", "<email>:<address>"),
        ("driver 10.18.10.3:10.0.0.2", "driver 10.18.10.3:<address>"),
    ]);
}

#[test]
fn an_ipv6_address_of_letters_is_no_rust_name() {
    check_both(&[
        ("from fdab::cafe", "from <address>"),
        ("lost fdab::cafe", "lost <address>"),
        ("host: dead::beef", "host: <address>"),
        ("peer:dead::beef", "peer:<address>"),
        ("from f32::add, in fade::add", "from f32::add, in fade::add"),
        ("to abc::def::ghi", "to abc::def::ghi"),
    ]);
}

#[test]
fn a_mark_is_no_label_of_the_address_after_it() {
    check_both(&[
        ("peers 10.0.0.2 dead::beef", "peers <address> dead::beef"),
        ("lost https://nas.example dead::beef", "lost https://<host> dead::beef"),
        ("peers 10.0.0.2 address dead::beef", "peers <address> address <address>"),
        ("connecting to\u{2026} dead::beef", "connecting to\u{2026} <address>"),
        ("connecting to \u{2026} dead::beef", "connecting to \u{2026} <address>"),
        ("peer:\u{2026} dead::beef", "peer:\u{2026} <address>"),
        // A word inside an address does not make the next number a version.
        ("build.local 10.0.0.5", "<address> <address>"),
        ("ann@studio.build Example 10.0.0.5", "<email> Example <address>"),
        ("driver ann@studio.example 10.0.0.5", "driver <email> <address>"),
        ("nas.local driver 10.18.10.3", "<address> driver 10.18.10.3"),
        ("nas.local driver Example 10.18.10.3", "<address> driver Example 10.18.10.3"),
    ]);
    check(
        unix,
        &[
            ("from \"Bar\" fade::add", "from \"\u{2026}\" fade::add"),
            ("from /Users/ann, fade::add", "from ~, fade::add"),
            ("driver \"Bar\" 10.18.10.3", "driver \"\u{2026}\" 10.18.10.3"),
        ],
    );
}

#[test]
fn percent_signs_hide_nothing_from_the_path_rules() {
    check_both(&[
        ("file:///%75sr/home/PrivatePerson/Documents/private.txt", "file:///<folder>/home/<folder>/Documents/<file>.txt"),
        ("file:///usr/%68ome/PrivatePerson/x.txt", "file:///<folder>/%68ome/<folder>/<file>.txt"),
        ("file:///usr/share/PrivatePerson", "file:///usr/share/PrivatePerson"),
        ("file:///Library/Fonts/Client%2Eotf", "file:///Library/Fonts/<file>%2Eotf"),
        ("file:///Library/Fonts/Client.%6Ftf now", "file:///Library/Fonts/<file>.%6Ftf now"),
        // Outside an address a percent sign is a character of the name.
        ("/Library/Fonts/Client%2Eotf", "/Library/Fonts/Client%2Eotf"),
    ]);
    let typed = Masks::new().mask("\"file:///Library/Fonts/Client%2Eotf\"", TextKind::Typed);
    assert_eq!(typed.as_str(), "\"file:///Library/Fonts/<file>%2Eotf\"", "a path that ends at a quote");
}

#[test]
fn a_folder_name_goes_on_after_an_extension_and_a_space() {
    check_both(&[
        ("/tmp/Client.ai Backups/Secret", "/tmp/<folder>/<folder>"),
        (r"D:\Client.ai Backups\Secret.pdf", r"D:\<folder>\<file>.pdf"),
        ("/tmp/x.ai failed 3/4", "/tmp/<file>.ai failed 3/4"),
        ("/tmp/x.ai 3/4 done", "/tmp/<file>.ai 3/4 done"),
        ("opened /tmp/a.ai and /tmp/b.ai", "opened /tmp/<file>.ai and /tmp/<file>.ai"),
        ("opened /tmp/a.ai /tmp/b.ai", "opened /tmp/<file>.ai /tmp/<file>.ai"),
        ("/tmp/x.ai read/write error", "/tmp/<file>.ai read/write error"),
        ("/tmp/x.ai image/png", "/tmp/<file>.ai image/png"),
        // What follows a file of the system is a path of its own.
        ("/usr/share/x.txt Harbor/y.ai", "/usr/share/<file>.txt <folder>/<file>.ai"),
    ]);
}

#[test]
fn a_frame_on_a_network_share_keeps_its_source() {
    for kind in [TextKind::Message, TextKind::EarlierLog] {
        let masked = Masks::new().mask(r"at \\server\build\crates\ui\src\frame.rs:12:3", kind);
        assert_eq!(masked.as_str(), r"at crates\ui\src\frame.rs:12:3");
        assert_eq!(Masks::new().mask(masked.as_str(), kind).as_str(), masked.as_str());
    }
    // A server can have the name of a source folder.
    for (line, want) in [
        (r"at \\crates\PrivateShare\frame.rs:12", r"at \\<folder>\<folder>\<file>.rs:12"),
        (r"at \\?\UNC\crates\build\apps\a.rs:12", r"at apps\a.rs:12"),
        (r"at \\?\UNC\crates\PrivateShare\frame.rs:12", r"at \\?\<folder>\<folder>\<folder>\<file>.rs:12"),
    ] {
        assert_eq!(Masks::new().mask(line, TextKind::Message).as_str(), want);
    }
    let relative = Masks::new().mask("at ../build/crates/ui/src/frame.rs:12:3", TextKind::EarlierLog);
    assert_eq!(relative.as_str(), "at <path>:12:3");
}

#[test]
fn a_value_in_light_quotes_can_have_a_line_break() {
    for kind in [TextKind::Message, TextKind::EarlierLog] {
        for (line, want) in [
            ("name 'Harbor\nHotel' rest", "name '\u{2026}' rest"),
            ("name `Harbor\nHotel\nBar` rest", "name `\u{2026}` rest"),
            ("name \u{2018}Harbor\u{2019}s\nHotel\u{2019} rest", "name \u{2018}\u{2026}\u{2019} rest"),
            // A stray apostrophe leaves the lines after it, up to another quote or a far one.
            ("the 'foo failed\nand 'Bar' too", "the 'foo failed\nand '\u{2026}' too"),
            ("the `foo failed\nand `Bar` too", "the `foo failed\nand `\u{2026}` too"),
            ("the 'foo failed\none\ntwo\nthe users' files", "the 'foo failed\none\ntwo\nthe users' files"),
        ] {
            let masks = Masks::new();
            assert_eq!(masks.mask(line, kind).as_str(), want, "{line}");
            assert_eq!(masks.mask(want, kind).as_str(), want, "masked twice: {line}");
        }
    }
}

#[test]
fn an_escaped_quote_closes_at_its_own_level() {
    check_both(&[
        (r#"password=\"two\\\"PrivateValue\" mode=debug"#, r#"password=\"<secret>\" mode=debug"#),
        (r#"password=\"ends in \\\\\" mode=debug"#, r#"password=\"<secret>\" mode=debug"#),
        (r#"password=\\\"two\" PrivateValue\\\" mode=debug"#, r#"password=\\\"<secret>\\\" mode=debug"#),
        (r#"password="two\\" mode=debug"#, r#"password="<secret>" mode=debug"#),
    ]);
    let typed = Masks::new().mask("password=\\\"two\" PrivateValue\nnext", TextKind::Typed);
    assert_eq!(typed.as_str(), "password=\\\"<secret>\nnext", "nothing closes the value at its level");
    check(unix, &[(r#"name \"two\\\"Private\" rest"#, "name \\\"\u{2026}\\\" rest")]);
}

#[test]
fn an_email_address_can_have_any_host() {
    check_both(&[
        // Top-level names in their ASCII form, and in scripts with vowel signs.
        ("sent to person@company.xn--p1ai today", "sent to <email> today"),
        ("person@xn--e1afmkfd.XN--P1AI.", "<email>."),
        ("person@company.\u{0b9a}\u{0bbf}\u{0b99}\u{0bcd}\u{0b95}\u{0baa}\u{0bcd}\u{0baa}\u{0bc2}\u{0bb0}\u{0bcd}, next", "<email>, next"),
        ("person@company.\u{0440}\u{0444}", "<email>"),
        // An accent as a character of its own, before and after the sign.
        ("jose\u{301}@cafe\u{301}.example", "<email>"),
        // Numbers.
        ("ann@192.168.1.20: refused", "<email>: refused"),
        ("ann@127.0.0.1", "<email>"),
        ("ann@[192.168.1.20]: refused", "<email>: refused"),
        ("mailto:ann@[IPv6:2001:db8::1] next", "mailto:<email> next"),
        ("ann@fe80::1c2b:3d4e next", "<email> next"),
        // No addresses.
        ("ann@[x] and ann@xn-- and icon@2x and core@1.2.3", "<user>@[x] and <user>@xn-- and icon@2x and core@1.2.3"),
        // The mark that makes a picture of a sign is no part of the address after it.
        ("\u{26a0}\u{fe0f}10.0.0.5", "\u{26a0}\u{fe0f}<address>"),
        ("1\u{fe0f}\u{20e3}10.0.0.5", "1\u{fe0f}\u{20e3}<address>"),
        ("1\u{fe0f}10.0.0.5:jose\u{301}@studio.example", "1\u{fe0f}<address>:<email>"),
        // Nor is a joiner after a number.
        ("10.0.0.5\u{200d} and nas.local\u{200d}", "<address>\u{200d} and <address>\u{200d}"),
        ("from fe80::1c2b:3d4e\u{200d}, aa:bb:cc:dd:ee:ff\u{301}", "from <address>\u{200d}, <address>\u{301}"),
        ("ann@10.0.0.5\u{200d} and cafe\u{301}.local", "<email>\u{200d} and <address>"),
    ]);
    // A long list is read once.
    let list = "ann@[10.0.0.5],".repeat(20_000);
    assert!(Masks::new().mask(&list, TextKind::Typed).as_str() == "<email>,".repeat(20_000));
}

#[test]
fn a_folder_name_can_start_with_any_sign() {
    check_both(&[
        ("/!PrivateFolder/settings.json", "/<folder>/<file>.json"),
        ("cannot open /!Private", "cannot open /<folder>"),
        ("/~ann.old/settings.json", "/<folder>/<file>.json"),
        ("/%Private/settings.json", "/<folder>/<file>.json"),
        ("/=Private/settings.json", "/<folder>/<file>.json"),
        ("/,Private/settings.json", "/<folder>/<file>.json"),
        ("/;Private/settings.json", "/<folder>/<file>.json"),
        ("/^Private/settings.json", "/<folder>/<file>.json"),
        ("/*Private/settings.json", "/<folder>/<file>.json"),
        ("/?Private/settings.json", "/<folder>/<file>.json"),
        ("/|Private/settings.json", "/<folder>/<file>.json"),
        ("/:Private/settings.json", "/<folder>/<file>.json"),
        ("/'Private'/settings.json", "/<folder>/<file>.json"),
        ("/)Private/settings.json", "/<folder>/<file>.json"),
        ("/tmp/}Private/settings.json", "/tmp/<folder>/<file>.json"),
        ("./!Private/settings.json", "./<folder>/<file>.json"),
        (r"\\!server\Clients\settings.json", r"\\<folder>\<folder>\<file>.json"),
        ("/\u{1f4c1} Private/settings.json", "/<folder>/<file>.json"),
        ("/\u{2605}Private/settings.json", "/<folder>/<file>.json"),
        ("/\u{2014}Private/settings.json", "/<folder>/<file>.json"),
        ("/\u{300c}Private\u{300d}/settings.json", "/<folder>/<file>.json"),
        // Slashes of the text.
        ("either /, /; or /! and (/) or /* x */ and /*x*/ and /%", "either /, /; or /! and (/) or /* x */ and /*x*/ and /%"),
        ("one<br />two and 3 / 4/5", "one<br />two and 3 / 4/5"),
        ("in (/tmp/), a/b and [/tmp/]", "in (/tmp/), a/b and [/tmp/]"),
        ("GET /?page=2 and a /= b", "GET /?page=2 and a /= b"),
        ("https://<host>/\u{2026} a/b", "https://<host>/\u{2026} a/b"),
    ]);
    let typed = Masks::new().mask("split at '/' or \"/\", then \"/;Private Plan/x.json\"", TextKind::Typed);
    assert_eq!(typed.as_str(), "split at '/' or \"/\", then \"/<folder>/<file>.json\"");
    let earlier = Masks::new().mask("read /!Private/settings.json: denied", TextKind::EarlierLog);
    assert_eq!(earlier.as_str(), "read <path>: denied");
}

#[test]
fn a_credential_after_its_scheme_needs_no_digit() {
    check_both(&[
        ("Bearer abcdefghijklmnopqrstuvwxyz", "Bearer <secret>"),
        ("bearer \"abcdefghijklmnopqrstuvwxyz\" next", "bearer \"<secret>\" next"),
        ("DPoP abcdefghijklmnopqrstuvwxyz", "DPoP <secret>"),
        // A short one, when it holds a name and a password.
        ("Basic dXNlcjpwYXNz", "Basic <secret>"),
        ("(Basic YTpiYw==), next", "(Basic <secret>), next"),
        ("Basic QWxhZGRpbjpvcGVuc2VzYW1l", "Basic <secret>"),
        ("Negotiate TlRMTVNTUAABAAAA", "Negotiate <secret>"),
        ("NTLM abcdefghijklmnopqr==", "NTLM <secret>"),
        ("token dXNlcjpwYXNzd29y", "token <secret>"),
        ("Digest username=\"kim\", realm=\"x\", response=\"0f\"", "Digest <secret>"),
        ("Digest algorithm=MD5, username=kim", "Digest <secret>"),
        ("Hawk id=\"kim\", ts=\"1\", mac=\"abc=\"", "Hawk <secret>"),
        ("glpat-abcdefghijklmnopqrst", "<secret>"),
        ("AKIAIOSFODNNEXAMPLEX", "<secret>"),
        // Words.
        ("bearer of the document", "bearer of the document"),
        ("basic internationalization, token AuthenticationProvider", "basic internationalization, token AuthenticationProvider"),
        ("basic: yes, digest mode=debug, negotiate = 2", "basic: yes, digest mode=debug, negotiate = 2"),
        ("npm_config_registry_and_more, ASIA_PACIFIC_SOUTHEAST", "npm_config_registry_and_more, ASIA_PACIFIC_SOUTHEAST"),
        ("password internationalization", "password internationalization"),
    ]);
}

#[test]
fn a_value_goes_on_after_its_closing_quote() {
    check_both(&[
        ("API_KEY=\"one\"UnmaskedSuffix command", "API_KEY=<secret> command"),
        ("API_KEY=\"\"UnmaskedValue command", "API_KEY=<secret> command"),
        ("password: \"one\"'two three' mode=debug", "password: <secret> mode=debug"),
        // A single quote before a letter reads as an apostrophe, so nothing closes the value on this line.
        ("password: \"one\"'two three'four mode=debug", "password: <secret>"),
        ("password='it'\\''s mine' mode=debug", "password=<secret> mode=debug"),
        ("password=\"one\"\" two\"\"three\" next", "password=<secret> next"),
        ("password=\"\"\"one two\"\"\" next", "password=<secret> next"),
        ("password=\"one\"-two.three, next", "password=<secret>, next"),
        ("password: \"one\"two, next", "password: <secret>, next"),
        ("password=\"one\"two,three next", "password=<secret> next"),
        ("(password=\"one\"two) next", "(password=<secret>) next"),
        ("api_key=Bearer 'one two', next", "api_key=<secret>, next"),
        ("[api_key=Bearer \"one two\"] next", "[api_key=<secret>] next"),
        ("Authorization: \"Bearer one\"two next", "Authorization: <secret>"),
        ("Cookie: 'one'\"two\" next\nlast", "Cookie: <secret>\nlast"),
        ("password=\"one\".two next", "password=<secret> next"),
        ("password=\"one\"\\ two next", "password=<secret> next"),
        ("password=\u{201c}one\u{201d}two next", "password=<secret> next"),
        ("password=\\\"one\\\"two next", "password=<secret> next"),
        ("token=\"abcdefgh12345678\"two next", "token=<secret> next"),
        ("api_key=Bearer \"one two\"three next", "api_key=<secret> next"),
        ("Bearer \"abcdefghijklmnopqrstuvwxyz\"two next", "Bearer <secret> next"),
        ("password=\"one\"'two next", "password=<secret>"),
        // The first part has no quotes.
        ("password=one\"two three\"four next", "password=<secret> next"),
        ("password=$'one two' next", "password=<secret> next"),
        // The value ends with its quote.
        ("password=\"one\", next", "password=\"<secret>\", next"),
        ("password=\"one\"; next", "password=\"<secret>\"; next"),
        ("(password=\"one\")", "(password=\"<secret>\")"),
        ("[password=\"one\"] next", "[password=\"<secret>\"] next"),
        ("password=\"one\". Next", "password=\"<secret>\". Next"),
        ("password=\"one\": next", "password=\"<secret>\": next"),
        ("password=\"one\"&mode=debug", "password=\"<secret>\"&mode=debug"),
        ("<a password=\"one\"/>", "<a password=\"<secret>\"/>"),
        ("password=\"one\"\\nnext", "password=\"<secret>\"\\nnext"),
    ]);
    let masks = Masks::new();
    for (line, want) in [
        ("{\"password\":\"one\",\"user\":\"kim\"}", "{\"password\":\"<secret>\",\"user\":\"kim\"}"),
        ("{\"password\":\"one\"two,\"user\":\"kim\"}", "{\"password\":<secret>,\"user\":\"kim\"}"),
        ("{\"password\":\"one\"\"user\":\"kim\"}", "{\"password\":\"<secret>\"\"user\":\"kim\"}"),
        ("\"password='one'\" failed", "\"password='<secret>'\" failed"),
        ("\"password=\\\"one\\\"\" failed", "\"password=\\\"<secret>\\\"\" failed"),
        ("password=p\"@ss mode=\"debug\"", "password=<secret> mode=\"debug\""),
    ] {
        assert_eq!(masks.mask(line, TextKind::Typed).as_str(), want, "{line}");
        assert_eq!(masks.mask(want, TextKind::Typed).as_str(), want, "masked twice: {line}");
    }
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
