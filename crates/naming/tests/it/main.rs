//! File-name templates. Moved with the token engine from LightCraft's rename tests.

use craft_naming::{
    DATE_DIRECTIVES, DateOrder, MAX_EXPANDED_BYTES, MAX_SERIAL_DIGITS, NameCase, NameInput, NamePart, TOKENS, begin_number_text, example_name,
    expand, expand_folder, expand_tokens, folder_template_error, format_date, name_from_parts, names_from_parts, next_begin_number, serial_width,
    token_example, unknown_tokens,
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

// Names from parts: a token or typed text each, one serial counter across the list.

fn shoot(n: usize) -> Vec<NameInput> {
    (1..=n)
        .map(|i| {
            let mut input = NameInput::new(format!("Img{i:02}.CR3"));
            input.date = "2026-09-30T14:05:09".into();
            input
        })
        .collect()
}

fn stem(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(s, _)| s)
}

#[test]
fn a_serial_number_pads_to_its_width_and_the_begin_number_shows_the_same_width() {
    let input = &shoot(1)[0];
    for digits in 1..=MAX_SERIAL_DIGITS {
        let parts = [NamePart::Serial { digits }];
        let shown = begin_number_text(&parts, 7).unwrap();
        assert_eq!(shown.len(), usize::from(digits), "begin number field for {digits} digits: {shown:?}");
        assert_eq!(stem(&name_from_parts(&parts, input, 7, 0, "jpg")), shown, "the name shows the number as the field does");
        assert_eq!(serial_width(&parts), Some(usize::from(digits)));
    }
    // wider numbers than the padding are written whole
    let wide = name_from_parts(&[NamePart::Serial { digits: 2 }], input, 12_345, 0, "");
    assert!(wide.contains("12345"), "{wide}");
    // no serial number: the begin number has no field
    let no_serial = [NamePart::Name(NameCase::AsIs), NamePart::SerialLetter { upper: false }, NamePart::Date(DateOrder::Mmdd)];
    assert_eq!(serial_width(&no_serial), None);
    assert_eq!(begin_number_text(&no_serial, 7), None);
    // the field takes the widest serial part
    let two = [NamePart::Serial { digits: 2 }, NamePart::Text("-".into()), NamePart::Serial { digits: 4 }];
    assert_eq!(begin_number_text(&two, 7).map(|t| t.len()), Some(4));
}

#[test]
fn one_counter_runs_across_the_list_in_order_and_the_next_begin_follows_the_last() {
    let inputs = shoot(4);
    let parts = [NamePart::Name(NameCase::AsIs), NamePart::Text("_".into()), NamePart::Serial { digits: 3 }];
    let names = names_from_parts(&parts, &inputs, 7, ".jpg");
    let serials: Vec<u32> = names.iter().map(|n| stem(n).rsplit_once('_').unwrap().1.parse().unwrap()).collect();
    assert_eq!(serials.first(), Some(&7), "{names:?}");
    assert!(serials.windows(2).all(|w| w[1] == w[0] + 1), "one step per file, in order: {names:?}");
    for (name, input) in names.iter().zip(&inputs) {
        assert!(name.starts_with(stem(&input.file_name)), "{name} keeps its own document name");
        assert!(name.ends_with(".jpg"), "{name}");
    }
    let next = next_begin_number(7, names.len());
    assert!(next > *serials.last().unwrap(), "the next save starts after the last number used");
    assert_eq!(next - serials.last().unwrap(), 1, "and leaves no gap");
    assert_eq!(example_name(&parts, &inputs[0], 7, ".jpg"), names[0], "the example is the first file's name");
    // a counter at its top stays there instead of wrapping
    assert_eq!(next_begin_number(u32::MAX - 1, 5), u32::MAX);
}

#[test]
fn serial_letters_count_the_files_from_a_whatever_the_begin_number() {
    let inputs = shoot(28);
    let lower = names_from_parts(&[NamePart::SerialLetter { upper: false }], &inputs, 7, "");
    let upper = names_from_parts(&[NamePart::SerialLetter { upper: true }], &inputs, 7, "");
    assert_eq!(lower[0], "a");
    assert!(lower.windows(2).take(25).all(|w| w[0] < w[1]), "a to z in order: {lower:?}");
    assert!(lower[26].len() > lower[25].len(), "after z the letters get longer: {} {}", lower[25], lower[26]);
    assert_ne!(lower[26], lower[27]);
    for (l, u) in lower.iter().zip(&upper) {
        assert_eq!(&l.to_uppercase(), u);
    }
}

#[test]
fn name_cases_and_date_orders() {
    let mut input = NameInput::new("Harbour Night.CR3");
    input.date = "2026-09-30T14:05:09".into();
    let name = |p: NamePart| name_from_parts(&[p], &input, 1, 0, "");
    assert_eq!(name(NamePart::Name(NameCase::AsIs)), "Harbour Night");
    assert_eq!(name(NamePart::Name(NameCase::Lower)), name(NamePart::Name(NameCase::AsIs)).to_lowercase());
    assert_eq!(name(NamePart::Name(NameCase::Upper)), name(NamePart::Name(NameCase::AsIs)).to_uppercase());
    // each order is the same date's digits: day, month, and the year in 2 or 4 digits
    let (year, yy, month, day) = ("2026", "26", "09", "30");
    for order in DateOrder::ALL {
        let v = name(NamePart::Date(order));
        assert!(v.chars().all(|c| c.is_ascii_digit()), "{order:?}: {v}");
        let (expect_order, with_year) = match order {
            DateOrder::Mmddyy => (vec![month, day, yy], true),
            DateOrder::Mmdd => (vec![month, day], false),
            DateOrder::Yyyymmdd => (vec![year, month, day], true),
            DateOrder::Yymmdd => (vec![yy, month, day], true),
            DateOrder::Yyddmm => (vec![yy, day, month], true),
            DateOrder::Ddmmyy => (vec![day, month, yy], true),
            DateOrder::Ddmm => (vec![day, month], false),
        };
        assert_eq!(v, expect_order.concat(), "{order:?}");
        assert_eq!(v.contains(yy), with_year, "{order:?}");
    }
    // the orders differ from each other
    let all: std::collections::HashSet<String> = DateOrder::ALL.iter().map(|o| name(NamePart::Date(*o))).collect();
    assert_eq!(all.len(), DateOrder::ALL.len());
    assert_eq!(NamePart::tokens().len(), 3 + usize::from(MAX_SERIAL_DIGITS) + 2 + DateOrder::ALL.len());
}

#[test]
fn typed_text_joins_the_parts_and_an_empty_result_keeps_the_original_name() {
    let input = &shoot(1)[0];
    let parts = [NamePart::Name(NameCase::AsIs), NamePart::Text("_".into()), NamePart::Text("Trip/1".into())];
    let name = name_from_parts(&parts, input, 1, 0, "jpg");
    assert!(name.starts_with("Img01_Trip"), "{name}");
    assert!(!name.contains('/'), "typed text can't add a folder: {name}");
    assert_eq!(stem(&name_from_parts(&[], input, 1, 0, "jpg")), stem(&input.file_name), "no parts: the original name");
    assert_eq!(stem(&name_from_parts(&[NamePart::Text(" . ".into())], input, 1, 0, "jpg")), stem(&input.file_name));
    let undated = NameInput::new("x.CR3");
    assert_eq!(stem(&name_from_parts(&[NamePart::Date(DateOrder::Yyyymmdd)], &undated, 1, 0, "")), "x", "no date: nothing from the date part");
    // the extension is taken with or without its dot
    assert_eq!(name_from_parts(&parts, input, 1, 0, ".jpg"), name_from_parts(&parts, input, 1, 0, "jpg"));
    assert!(!name_from_parts(&parts, input, 1, 0, "").contains('.'), "no extension asked for, none added");
    // one huge typed part is cut, not copied whole
    let huge = name_from_parts(&[NamePart::Text("é".repeat(1 << 20))], input, 1, 0, "");
    assert!(huge.len() <= MAX_EXPANDED_BYTES, "{}", huge.len());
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

/// Names a file system refuses can't be saved. What tells the files apart stays.
#[test]
fn a_long_value_is_cut_to_a_name_a_file_system_holds() {
    let units = |s: &str| s.encode_utf16().count();
    for title in ["A very long caption. ".repeat(40), "日本語の長い題名".repeat(40), "🏔️".repeat(200)] {
        let mut input = NameInput::sample();
        input.title = title.clone();
        let names: Vec<_> = (1..=2).map(|seq| expand("{title} by {creator}_{seq:3}", &input, seq)).collect();
        for (name, end) in names.iter().zip([" by Ann Lee_001.CR3", " by Ann Lee_002.CR3"]) {
            assert!(name.len() <= 255 && name.len() > 240, "{} {name}", name.len());
            assert!(name.ends_with(end), "{name}");
            assert!(title.starts_with(name.strip_suffix(end).unwrap()), "{name}");
        }
        // Alone, in a folder, and twice.
        for name in expand_folder("{title}/{title}{title}", &input, 1) {
            assert!(name.len() <= 255 && name.len() > 200, "{} {name}", name.len());
            assert_eq!(name, name.trim_matches(['.', ' ']));
        }
    }

    let long = NameInput::new(format!("{}.psd", "n".repeat(250)));
    let parts = [NamePart::Name(NameCase::Upper), NamePart::Text("_web_".into()), NamePart::Serial { digits: 2 }];
    let name = name_from_parts(&parts, &long, 7, 0, "jpeg");
    assert!(name.len() <= 255 && name.starts_with("NNN") && name.ends_with("N_web_07.jpeg"), "{name}");
    // Typed text alone.
    let name = name_from_parts(&[NamePart::Text("t".repeat(400))], &long, 7, 0, "jpeg");
    assert!(name.len() <= 255 && name.ends_with("t.jpeg"), "{name}");
    // Cut to a device name, which gains a dash.
    let name = name_from_parts(&[NamePart::Text("CONTEST".into())], &long, 7, 0, &"e".repeat(251));
    assert!(name.len() <= 255 && name.starts_with("CO"), "{name}");
    assert!(expand(&"t".repeat(400), &long, 1).len() <= 255);
    // Spaces at the start are dropped, so they don't use up the length.
    let mut spaced = NameInput::sample();
    spaced.title = " ".repeat(256) + &"A".repeat(256);
    assert!(expand("{title}", &spaced, 1).starts_with("AAA"));
    assert!(expand_folder("{title}", &spaced, 1)[0].starts_with("AAA"));
    // The end of the original name isn't lost to a cut.
    let numbered = NameInput::new(format!("{}0042.CR3", "n".repeat(247)));
    assert!(expand("{name} {num}", &numbered, 1).ends_with("n 0042.CR3"));

    // Windows and macOS count UTF-16 code units, so an original past 255 bytes keeps its name there.
    let japanese = NameInput::new(format!("{}.CR3", "長".repeat(200)));
    assert_eq!(expand("{name}", &japanese, 1), japanese.file_name);
    let name = expand("{name}{name}_{seq}", &japanese, 1);
    assert!(units(&name) <= 255 && units(&name) > 240 && name.ends_with("_1.CR3"), "{name}");
}

/// The extension asked for is kept as it is, even one that spells a device name; the device check
/// is for the part before the first dot.
#[test]
fn an_extension_is_kept_even_when_it_spells_a_device_name() {
    let input = &shoot(1)[0];
    let parts = [NamePart::Text("photo".into())];
    for ext in ["aux", ".con", "NUL", "lpt1"] {
        let name = name_from_parts(&parts, input, 1, 0, ext);
        assert!(name.ends_with(ext.trim_start_matches('.')), "{ext:?} gave {name:?}");
    }
    assert!(name_from_parts(&[NamePart::Text("CON".into())], input, 1, 0, "aux").starts_with("CON-."), "the stem is still protected");
}
