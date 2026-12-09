//! File-name templates. Moved with the token engine from LightCraft's rename tests.

use craft_naming::{
    DATE_DIRECTIVES, MAX_EXPANDED_BYTES, NameInput, TOKENS, expand, expand_folder, expand_tokens, folder_template_error, format_date, token_example,
    unknown_tokens,
};

#[test]
fn folder_templates_stay_inside_the_destination() {
    let mut p = NameInput::sample();
    assert_eq!(expand_folder("{date:%Y}/{date:%Y%m%d}", &p, 1), vec!["2026", "20260114"]);
    assert_eq!(expand_folder("{date:%Y}\\{date:%Y-%m}", &p, 1), vec!["2026", "2026-01"], "backslash separates too");
    assert_eq!(expand_folder("{date:%Y}/{date:%B}", &p, 1), vec!["2026", "January"]);
    assert_eq!(expand_folder("{date:%Y}/{date:%m %b}", &p, 1), vec!["2026", "01 Jan"]);
    // metadata can't add levels or climb out
    p.camera = "../../etc/x".into();
    p.title = "..".into();
    assert_eq!(expand_folder("{camera}/{title}/{date:%Y}", &p, 1), vec!["-..-etc-x", "unknown", "2026"]);
    p.camera = "C:\\Windows".into();
    assert_eq!(expand_folder("{camera}", &p, 1), vec!["C--Windows"]);
    // missing metadata → `unknown`
    p.camera.clear();
    p.date = "2026-01-20T10:00:00".into();
    assert_eq!(expand_folder("{camera}//{date:%Y%m%d}", &p, 1), vec!["unknown", "20260120"]);
    for bad in ["", "  ", "/abs/{date}", "\\\\server\\x", "C:/x", "c:x", "~/x", "../{date}", "{date}/../x", "a/./b", "{date:%Y}/.."] {
        assert!(folder_template_error(bad).is_some(), "{bad:?} should be rejected");
    }
    for ok in ["{date:%Y}/{date:%Y%m%d}", "Trips/{camera}", "{date}", "a//b"] {
        assert_eq!(folder_template_error(ok), None, "{ok:?}");
    }
    // even unchecked, rejected levels are skipped rather than followed
    assert_eq!(expand_folder("/../{date:%Y}/./x", &p, 1), vec!["2026", "x"]);
}

/// The help lists exactly what `expand_tokens` understands: every listed tag (and alias) is
/// replaced, never left literal, and the help's examples match the documented behaviour.
#[test]
fn token_help_matches_the_implementation() {
    let p = NameInput::sample();
    for t in TOKENS {
        for tag in std::iter::once(&t.tag).chain(t.aliases) {
            let v = expand_tokens(tag, &p, 1, 1);
            assert!(!v.contains('{'), "{tag} is not a known token (expanded to {v:?})");
            assert!(!v.is_empty(), "{tag}: the sample input should give an example");
        }
    }
    assert_eq!(token_example("{seq:3}"), "001");
    assert_eq!(token_example("{date}"), "20260114");
    assert_eq!(token_example("{date:%Y%m%d_%H%M%S}"), "20260114_055848");
    assert_eq!(token_example("{ext}"), "CR3");
    assert_eq!(expand("{date:%Y%m%d_%H%M%S}_{seq:3}", &p, 1), "20260114_055848_001.CR3");
    for (d, _) in DATE_DIRECTIVES {
        let v = format_date("2026-01-14T05:58:48", d);
        assert!(!v.contains('%') || *d == "%%", "{d} is not a known directive");
    }
    assert_eq!(format_date("2026-09-30T14:05:00", "%B %b"), "September Sep");
    assert_eq!(format_date("2026-12-01T00:00:00", "%d %B %Y"), "01 December 2026");
    // a month that isn't 01–12 gives no name instead of panicking
    for bad in ["2026-00-01", "2026-13-01", "2026-x", "", "2026-é1-01"] {
        assert_eq!(format_date(bad, "%B|%b"), "|", "{bad:?}");
    }
    assert_eq!(unknown_tokens("{date}_{camra}-{seq:2}{x}{camra}"), vec!["{camra}".to_string(), "{x}".to_string()]);
    assert!(unknown_tokens("{name}{ext}{date:%Y}").is_empty());
}

#[test]
fn templates() {
    let mut p = NameInput::new("IMG_0042.CR2");
    p.date = "2026-09-30T14:05:09".into();
    p.camera = "Model X/2".into();
    p.title = "Sunset: beach".into();
    assert_eq!(expand("{name}", &p, 1), "IMG_0042.CR2");
    assert_eq!(expand("Trip-{seq:3}", &p, 7), "Trip-007.CR2");
    assert_eq!(expand("{date}_{name}", &p, 1), "20260930_IMG_0042.CR2");
    assert_eq!(expand("{date:%Y-%m-%d %H.%M.%S}", &p, 1), "2026-09-30 14.05.09.CR2");
    assert_eq!(expand("{camera} {title}", &p, 1), "Model X-2 Sunset- beach.CR2");
    assert_eq!(expand("{unknown}-{seq}", &p, 12), "{unknown}-12.CR2");
    assert_eq!(expand("  ", &p, 1), "IMG_0042.CR2", "empty template keeps the name");
    assert_eq!(expand("../{name}", &p, 1), "-IMG_0042.CR2", "no path components");
}

#[test]
fn number_folder_and_metadata_tokens() {
    let mut p = NameInput::new("DSC_0815.NEF");
    p.folder = "2026-09 Coast".into();
    p.lens = "24-70mm F2.8".into();
    p.iso = Some(400);
    p.creator = "A. Person".into();
    p.rating = 4;
    assert_eq!(expand("{folder}_{num}", &p, 1), "2026-09 Coast_0815.NEF");
    assert_eq!(expand("{rating}star-{iso}-{lens}-{creator}", &p, 1), "4star-400-24-70mm F2.8-A. Person.NEF");
    // no number at the end of the name / no folder: empty
    p.file_name = "beach.NEF".into();
    p.folder.clear();
    assert_eq!(expand("{folder}{name}{num}", &p, 1), "beach.NEF");
    // a bare {seq} is padded to the caller's width
    assert_eq!(expand_tokens("{seq}|{seq:2}", &p, 7, 3), "007|07");
}

/// A token repeated many times with a long value is cut at the expansion cap, not multiplied into
/// gigabytes, and expansion stops there: with a one-byte prefix the cut falls inside a character, and
/// the tags after it are not expanded any more (each would copy the whole value).
#[test]
fn token_expansion_stops_at_the_output_cap() {
    let mut p = NameInput::sample();
    p.title = "é".repeat(100_000);
    let out = expand_tokens(&"{title}".repeat(10_000), &p, 1, 1);
    assert!(out.len() <= MAX_EXPANDED_BYTES && out.len() > MAX_EXPANDED_BYTES - 2, "{}", out.len());
    let calls = std::cell::Cell::new(0usize);
    let counted = |name: &str, _: Option<&str>, _: &str| {
        calls.set(calls.get() + 1);
        (name == "big").then(|| "é".repeat(100_000))
    };
    let out = craft_naming::expand_tokens_with(&format!("a{}", "{big}".repeat(10_000)), &p, 1, 1, &counted);
    assert!(out.len() <= MAX_EXPANDED_BYTES && out.len() > MAX_EXPANDED_BYTES - 4, "{}", out.len());
    assert!(calls.get() < 20, "expansion went on after the cap: {} tags expanded", calls.get());
    p.title = "Harbour".into();
    assert_eq!(expand_tokens("a-{title}-b", &p, 1, 1), "a-Harbour-b", "ordinary templates are unchanged");
}

/// A value of dots and spaces can't become a `..` level or name once trimmed.
#[test]
fn dots_and_spaces_never_make_a_parent_level() {
    let mut p = NameInput::sample();
    for title in [". .. .", " .. ", ". . .", "..", " . "] {
        p.title = title.into();
        let levels = expand_folder("x/{title}", &p, 1);
        assert!(levels.iter().all(|l| l != ".." && l != "."), "{title:?} gave {levels:?}");
        let name = expand("{title}", &p, 1);
        assert!(!name.starts_with('.'), "{title:?} gave {name:?}");
    }
}

/// An input without a date gives nothing for `{date}`, like every other missing value.
#[test]
fn a_missing_date_expands_to_nothing() {
    let p = NameInput::new("IMG_0042.CR3");
    assert_eq!(expand_tokens("{date}|{date:%Y-%m}", &p, 1, 1), "|");
    assert_eq!(expand("{date}_{name}", &p, 1), "_IMG_0042.CR3");
}

/// A Windows device name (`CON`, `nul`, `LPT1`, also before a dot) becomes an ordinary name, in a
/// file name and in a folder level; names that only start like one stay as they are.
#[test]
fn windows_device_names_become_ordinary_names() {
    let mut p = NameInput::new("IMG_0042.CR3");
    for title in ["CON", "nul", "Aux", "LPT1", "com9", "CON.backup", "prn ", "COM\u{b9}"] {
        p.title = title.into();
        let name = expand("{title}", &p, 1);
        let base = name.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
        assert_ne!(base, title.split('.').next().unwrap().trim_end().to_ascii_uppercase(), "{title:?} gave {name:?}");
        assert!(name.to_ascii_uppercase().starts_with(&title.trim_end().split('.').next().unwrap().to_ascii_uppercase()), "{name:?} keeps the text");
        let levels = expand_folder("{title}", &p, 1);
        assert_ne!(levels[0].to_ascii_uppercase(), title.trim_end().to_ascii_uppercase(), "{title:?} gave {levels:?}");
    }
    for ordinary in ["CONTACT", "console", "COM10", "LPT", "Nullarbor", "auxiliary"] {
        p.title = ordinary.into();
        assert_eq!(expand("{title}", &p, 1), format!("{ordinary}.CR3"));
    }
}
