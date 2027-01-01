use super::*;
use craft_ui::testing::trial;

fn filters() -> Vec<Filter> {
    vec![Filter::new("Document", &["doc"]), Filter::new("Drawing", &["ai"]), Filter::new("Picture", &["jpg", "jpeg"])]
}

/// The menu lists the types with an extension; "every file" types and ones without an extension stay out, and a
/// panel left with one type gets no menu.
#[trial]
fn the_menu_lists_types_with_extensions_and_needs_two() {
    assert_eq!(entries(&filters()), [0, 1, 2]);
    let mixed = [Filter::new("Document", &["doc"]), Filter::new("All files", &["*"]), Filter::new("Any", &[]), Filter::new("Drawing", &[".ai"])];
    assert_eq!(entries(&mixed), [0, 3], "the dot is not part of the extension");
    assert!(entries(&[Filter::new("Document", &["doc"]), Filter::new("All files", &["*"])]).is_empty());
    assert!(entries(&[]).is_empty());
}

/// Two types with one name both stay in the menu, under different titles; other titles are the names.
#[trial]
fn types_that_share_a_name_get_different_titles() {
    let twice = [Filter::new("Document", &["doc"]), Filter::new("Document", &["docx"]), Filter::new("Drawing", &["ai"])];
    let listed = entries(&twice);
    assert_eq!(listed, [0, 1, 2]);
    let shown = titles(&twice, &listed);
    assert_eq!(shown.len(), listed.len());
    assert!(shown.iter().enumerate().all(|(i, t)| !shown[..i].contains(t)), "{shown:?}");
    assert_eq!(shown[2], "Drawing");
    for set in [
        vec![Filter::new("Document", &["doc"]), Filter::new("Document", &["doc"])],
        vec![Filter::new("X (x) 2", &["a"]), Filter::new("X", &["x"]), Filter::new("X", &["x"])],
        vec![Filter::new("X", &["x"]), Filter::new("X", &["x"]), Filter::new("X (x) 2", &["a"]), Filter::new("X (x)", &["b"])],
    ] {
        let shown = titles(&set, &entries(&set));
        assert_eq!(shown.len(), set.len());
        assert!(shown.iter().enumerate().all(|(i, t)| !shown[..i].contains(t)), "{shown:?}");
    }
}

/// The answer reports the chosen type, unless the user typed another listed type's extension; a name the panel kept
/// when a choice could not rename it keeps the chosen type.
#[trial]
fn a_typed_extension_of_another_type_is_the_type_saved() {
    let all = filters();
    let listed = entries(&all);
    let (kept, opened) = (Some("Untitled-1.doc"), Some("Untitled-1.doc"));
    let answer = |returned, kept| answered_type(returned, kept, opened, &all, &listed, 1);
    assert_eq!(answer("Untitled-1.ai", None), Some(1));
    assert_eq!(answer("Untitled-1.doc", kept), Some(1), "the panel kept the opened name");
    assert_eq!(answer("Other.doc", kept), Some(0), "the user typed a new name after that");
    assert_eq!(answer("Untitled-1.doc", None), Some(0), "the user typed the first type's extension back");
    assert_eq!(answer("photo.JPEG", kept), Some(2), "the user typed another type's extension");
    assert_eq!(answer("Other.doc", Some("Other.doc")), Some(1), "a kept name with the opened extension");
    assert_eq!(answer("Other.jpg", Some("Other.jpg")), Some(2), "a kept name with another type's extension keeps that type");
    assert_eq!(answer("notes.v2", None), Some(1));
    assert_eq!(answer("art", None), Some(1));
    assert_eq!(answered_type("art.ai", None, opened, &all, &listed, 9), None, "a position the menu doesn't have");
}

#[trial]
fn the_suggested_name_chooses_its_type_and_any_other_the_first() {
    let all = filters();
    let listed = entries(&all);
    for (name, at) in [("Untitled-1.doc", 0), ("art.AI", 1), ("photo.jpeg", 2), ("Untitled-1", 0), ("notes.v2", 0), ("", 0)] {
        assert_eq!(initial(name, &all, &listed, composed), at, "{name}");
    }
}

/// Choosing a type replaces the extension of another listed type, keeps one of its own and adds its own after any
/// other dot in the name.
#[trial]
fn choosing_a_type_gives_the_name_its_extension() {
    let all = filters();
    let drawing = &all[1];
    for (name, expected) in [
        ("Untitled-1.doc", "Untitled-1.ai"),
        ("Plan 1.DOC", "Plan 1.ai"),
        ("photo.jpeg", "photo.ai"),
        ("art.ai", "art.ai"),
        ("art.AI", "art.AI"),
        ("art", "art.ai"),
        ("art.v2", "art.v2.ai"),
        ("", ""),
    ] {
        assert_eq!(renamed(name, drawing, &all, composed), expected, "{name}");
    }
    assert_eq!(renamed("photo.jpeg", &all[2], &all, composed), "photo.jpeg", "a second extension of the chosen type stays");
}

/// A sequence of choices (A to B to C) ends with C's extension, and back to A gives A's.
#[trial]
fn each_choice_follows_the_previous_one() {
    let all = filters();
    let mut name = "Untitled-1.doc".to_owned();
    for (at, ext) in [(1, "ai"), (2, "jpg"), (0, "doc")] {
        name = renamed(&name, &all[at], &all, composed);
        assert_eq!(Path::new(&name).extension().and_then(|e| e.to_str()), Some(ext));
        assert_eq!(Path::new(&name).file_stem().and_then(|e| e.to_str()), Some("Untitled-1"));
    }
}

/// Two types with an extension each that ends in `gz`, and a third.
fn archives() -> Vec<Filter> {
    vec![Filter::new("Gzip", &["gz"]), Filter::new("Archive", &["tar.gz"]), Filter::new("Zip", &["zip"])]
}

/// An extension with a dot in it is replaced, kept and added whole, and the last part the panel left of it counts as it.
#[trial]
fn a_compound_extension_is_renamed_whole() {
    let all = archives();
    for (name, at, expected) in [
        ("backup.tar.gz", 2, "backup.zip"),
        ("my.backup.TAR.GZ", 2, "my.backup.zip"),
        ("backup.tar.gz", 1, "backup.tar.gz"),
        ("backup.tar.gz", 0, "backup.gz"),
        ("backup.gz", 1, "backup.tar.gz"),
        ("backup.zip", 1, "backup.tar.gz"),
        ("backup.tar", 2, "backup.tar.zip"),
        (".tar.gz", 2, ".tar.zip"),
    ] {
        assert_eq!(renamed(name, &all[at], &all, composed), expected, "{name}");
    }
    let without_gzip = &all[1..];
    assert_eq!(renamed("backup.gz", &all[2], without_gzip, composed), "backup.zip", "the panel left the last part of `tar.gz`");
    assert_eq!(renamed("backup.gz", &all[1], without_gzip, composed), "backup.tar.gz");
    let without_archives = [Filter::new("Drawing", &["ai"]), all[2].clone()];
    assert_eq!(renamed("backup.gz", &all[2], &without_archives, composed), "backup.gz.zip", "no type has `gz`");
}

/// The panel opens on, and the answer reports, the type with the longest extension the name ends with; an extension of
/// the chosen type keeps that type.
#[trial]
fn a_compound_extension_names_its_type() {
    let all = archives();
    let listed = entries(&all);
    for (name, at) in [("backup.tar.gz", 1), ("backup.TAR.gz", 1), ("backup.gz", 0), ("backup.tar", 0), ("backup.zip", 2)] {
        assert_eq!(initial(name, &all, &listed, composed), at, "{name}");
    }
    let answer = |returned, kept, opened, chosen| answered_type(returned, kept, opened, &all, &listed, chosen);
    assert_eq!(answer("backup.tar.gz", None, None, 2), Some(1), "typed with Zip chosen");
    assert_eq!(answer("backup.gz", None, None, 2), Some(0));
    assert_eq!(answer("backup.tar.gz", None, None, 0), Some(0), "the name has the chosen type's extension");
    let kept = Some("backup.gz");
    assert_eq!(answer("backup.gz", kept, kept, 1), Some(1), "the panel kept the opened name");
    assert_eq!(answer("backup.gz", kept, Some("backup.tar.gz"), 1), Some(0), "the opened name had another extension");

    // A type that allows every file is not in the menu, so its extensions don't name a type.
    let any = [all[0].clone(), all[2].clone(), Filter::new("All files", &["*", "tar.gz"])];
    assert_eq!(answered_type("backup.tar.gz", None, None, &any, &entries(&any), 1), Some(0));
    assert_eq!(initial("backup.tar.gz", &[any[1].clone(), any[0].clone(), any[2].clone()], &[0, 1], composed), 1);

    let without_gzip = &all[1..];
    assert_eq!(answered_type("backup.gz", None, None, without_gzip, &entries(without_gzip), 0), Some(0), "the panel's `gz` for `tar.gz`");
}

/// The panel is allowed the last part of an extension with a dot in it, once.
#[trial]
fn the_panel_is_allowed_the_last_part_of_a_compound_extension() {
    let all = archives();
    let listed = entries(&all);
    assert_eq!(allowed(&all, &listed, 1), ["gz", "zip"]);
    assert_eq!(allowed(&all, &listed, 2), ["zip", "gz"]);
    let globbed = [Filter::new("Archive", &["t?r.gz", "tgz"]), Filter::new("Zip", &["zip"])];
    assert_eq!(allowed(&globbed, &entries(&globbed), 0), ["t?r.gz", "tgz", "zip"], "a glob names no extension to add");
}

/// The answer has the whole extension of the chosen type where the panel put only its last part on the name, also when
/// another type has that part. A `gz` the user typed stays where a type has it, and is otherwise no extension of a type.
#[trial]
fn a_shortened_compound_extension_is_completed() {
    let all = archives();
    let without_gzip = &all[1..];
    let globbed = &[Filter::new("Archive", &["t?r.gz"]), Filter::new("Volume", &["nii.gz"])];
    for (filters, chosen, field, returned, expected) in [
        (&globbed[..], 0, "backup.tar.gz", "backup.tar.gz", None),
        (globbed, 0, "backup.gz", "backup.gz", None),
        (&all, 1, "backup", "backup.gz", Some("backup.tar.gz")),
        (&all, 1, "my.v2", "my.v2.GZ", Some("my.v2.tar.gz")),
        (&all, 1, "backup.gz", "backup.gz", None),
        (&all, 1, "backup.tar", "backup.tar.gz", None),
        (&all, 1, "backup.zip", "backup.zip", None),
        (&all, 0, "backup", "backup.gz", None),
        (&all, 2, "backup.gz", "backup.gz", None),
        (without_gzip, 0, "backup.gz", "backup.gz", Some("backup.tar.gz")),
        (without_gzip, 1, "backup.gz", "backup.gz", Some("backup.gz.zip")),
        (without_gzip, 1, "backup", "backup.zip", None),
    ] {
        let completed = none_passed(filters).completed(returned, field, true, filters, &entries(filters), chosen);
        assert_eq!(completed.as_deref(), expected, "{returned} for {field} as {chosen}");
    }
}

/// A sheet on screen changes only the part of a name after its last dot: the answer has the name the choice gave, and a
/// later choice starts from it.
#[trial]
fn a_name_the_sheet_changed_in_part_is_completed() {
    let all = archives();
    let listed = entries(&all);
    for choices in [
        &[("backup.tar.gz", 2, "backup.tar.zip", "backup.zip"), ("backup.tar.zip", 1, "backup.tar.gz", "backup.tar.gz")][..],
        &[("backup.tar.gz", 0, "backup.tar.gz", "backup.gz"), ("backup.tar.gz", 2, "backup.tar.zip", "backup.zip")],
        &[("my.backup.zip", 1, "my.backup.gz", "my.backup.tar.gz"), ("my.backup.gz", 0, "my.backup.gz", "my.backup.gz")],
        &[("backup", 1, "backup.gz", "backup.tar.gz"), ("backup.gz", 2, "backup.zip", "backup.zip")],
        &[("backup.TAR.GZ", 1, "backup.TAR.GZ", "backup.TAR.GZ"), ("backup.TAR.GZ", 2, "backup.TAR.zip", "backup.zip")],
        &[("1/2.tar.gz", 2, "1:2.tar.zip", "1:2.zip")],
        // The field reads the name given, not the one the sheet shows.
        &[("backup.tar.gz", 2, "backup.tar.zip", "backup.zip"), ("backup.zip", 0, "backup.tar.gz", "backup.gz")],
        // The field spells the letters another way than the sheet did.
        &[("café.tar.gz", 2, "café.tar.zip", "café.zip"), ("cafe\u{301}.zip", 0, "café.tar.gz", "café.gz")],
        // The name has the first part of the extension already.
        &[("backup.tar", 1, "backup.tar.gz", "backup.tar.gz")],
    ] {
        let mut passed = none_passed(&all);
        for &(field, at, returned, expected) in choices {
            passed.add(&choose(field, &all, &listed, at, &passed, |_, _| {}).expect("a position of the menu"));
            let completed = passed.completed(returned, returned, false, &all, &listed, at);
            assert_eq!(completed.as_deref().unwrap_or(returned), expected, "{field}");
            assert_eq!(answered_type(expected, None, Some(choices[0].0), &all, &listed, at), Some(at), "{field}");
        }
    }

    // The user typed another name after the choice: the sheet shows `gz` for `tar.gz` there too.
    let after = |filters: &[Filter], returned: &str, exists: bool| {
        let mut passed = none_passed(filters);
        passed.add(&choose("backup.zip", filters, &entries(filters), 1, &passed, |_, _| {}).expect("a position of the menu"));
        passed.completed(returned, returned, exists, filters, &entries(filters), 1)
    };
    assert_eq!(after(&all, "notes.gz", false).as_deref(), Some("notes.tar.gz"));
    assert_eq!(after(&all, "notes.gz", true), None, "a file the panel asked about replacing");
    assert_eq!(after(&all, "backup.gz", true).as_deref(), Some("backup.tar.gz"), "the name the choice gave");
    assert_eq!(after(&all, "notes.zip", false), None);
    let tgz_first = [all[0].clone(), Filter::new("Archive", &["tgz", "tar.gz"]), all[2].clone()];
    assert_eq!(after(&tgz_first, "notes.gz", false), None, "the choice gave `tgz`, so the user typed `gz`");
    let with_volume = [Filter::new("Volume", &["nii.gz"]), all[1].clone(), all[2].clone()];
    assert_eq!(after(&with_volume, "scan.nii.gz", false), None, "another type has the whole extension");
}

/// The panel may return an accented letter of an extension decomposed, one byte longer than the filter has it: the name
/// still loses the whole extension, keeps one it has, and names its type.
#[trial]
fn an_extension_returned_in_another_spelling_is_completed() {
    let all = [Filter::new("Gzip", &["gz"]), Filter::new("Archive", &["rés.gz"]), Filter::new("Zip", &["zip"])];
    let listed = entries(&all);
    for (field, at, returned, expected) in [
        ("backup.rés.gz", 2, "backup.re\u{301}s.zip", Some("backup.zip")),
        ("backup.rés.gz", 0, "backup.re\u{301}s.gz", Some("backup.gz")),
        // The name had the first part of the extension already.
        ("backup.rés", 1, "backup.re\u{301}s.gz", None),
    ] {
        let mut passed = none_passed(&all);
        passed.add(&choose(field, &all, &listed, at, &passed, |_, _| {}).expect("a position of the menu"));
        assert_eq!(passed.completed(returned, field, false, &all, &listed, at).as_deref(), expected, "{field} as {at}");
    }

    // No choice was made, and no type lists `gz` alone.
    let (without_gzip, returned) = (&all[1..], "backup.re\u{301}s.gz");
    let completed = none_passed(without_gzip).completed(returned, "backup.rés.gz", false, without_gzip, &entries(without_gzip), 0);
    assert_eq!(completed, None, "the name has the whole extension");

    let passed = none_passed(&all);
    assert_eq!(passed.answered_type(returned, None, None, &all, &listed, 1), Some(1));
    assert_eq!(passed.answered_type(returned, None, None, &all, &listed, 2), Some(1), "typed with Zip chosen");
    let (kept, opened) = (Some("cafe\u{301}.gz"), Some("café.gz"));
    assert_eq!(passed.answered_type("café.gz", kept, opened, &all, &listed, 2), Some(2), "the panel kept the opened name");
    let kept = passed.answered_type(returned, Some("backup.rés.gz"), Some("backup.rés.gz"), &all, &listed, 2);
    assert_eq!(kept, Some(1), "the save flow does not find the opened extension on the name");

    // The save flow would add the extension again.
    assert!(passed.has_extension_respelled(returned, &all[1]));
    for (name, at) in [("backup.rés.gz", 1), ("cafe\u{301}.gz", 0), (returned, 2)] {
        assert!(!passed.has_extension_respelled(name, &all[at]), "{name}");
    }
}

/// An extension the panel returns in capitals is the listed one, with the accent in either spelling on either side. One
/// added to a name is spelled as the filter has it.
#[trial]
fn an_accented_extension_in_capitals_is_the_listed_one() {
    for listed_as in ["rés.gz", "re\u{301}s.gz"] {
        let all = [Filter::new("Gzip", &["gz"]), Filter::new("Archive", &[listed_as]), Filter::new("Zip", &["zip"])];
        let listed = entries(&all);
        let passed = none_passed(&all);
        for returned in ["backup.RE\u{301}S.gz", "backup.RÉS.GZ"] {
            // No type lists `gz` alone, so a name without the whole extension would get it.
            let without_gzip = &all[1..];
            let completed = none_passed(without_gzip).completed(returned, returned, false, without_gzip, &entries(without_gzip), 0);
            assert_eq!(completed, None, "{returned} has {listed_as}");
            assert_eq!(passed.answered_type(returned, None, None, &all, &listed, 2), Some(1), "{returned} for {listed_as}");
            let as_listed = ends_with_extension(returned, listed_as);
            assert_eq!(passed.has_extension_respelled(returned, &all[1]), !as_listed, "{returned} for {listed_as}");
        }
        let added = passed.completed("backup.gz", "backup", false, &all, &listed, 1);
        assert_eq!(added, Some(format!("backup.{listed_as}")));
    }

    let globbed = [Filter::new("Archive", &["r?s.gz", "[é]x"]), Filter::new("Zip", &["zip"])];
    let passed = none_passed(&globbed);
    for returned in ["backup.RE\u{301}S.gz", "backup.E\u{301}X"] {
        assert_eq!(passed.completed(returned, returned, false, &globbed, &entries(&globbed), 0), None, "{returned}");
        assert!(passed.has_extension_respelled(returned, &globbed[0]), "{returned}");
    }
    // In lowercase the range is `[à-ß]`, which is empty.
    let ranged = [Filter::new("Archive", &["[À-ß]r.gz", "tar.gz"]), Filter::new("Zip", &["zip"])];
    let completed = none_passed(&ranged).completed("backup.Ær.gz", "backup.Ær.gz", false, &ranged, &entries(&ranged), 0);
    assert_eq!(completed, None, "the glob matches the name as returned");

    // The field kept a name whose capitals differ from the returned one's: the user typed the returned one.
    let all = archives();
    let answer = |kept| none_passed(&all).answered_type("CAFÉ.gz", Some(kept), Some("café.gz"), &all, &entries(&all), 2);
    assert_eq!((answer("CAFE\u{301}.gz"), answer("café.gz")), (Some(2), Some(0)));
}

/// A capital sigma is the listed one, whichever of its two small letters the filter has and whatever is before it.
#[trial]
fn an_extension_with_a_capital_sigma_is_the_listed_one() {
    let all = [Filter::new("Archive", &["Σ", "τες", "τες.gz"]), Filter::new("Zip", &["zip"])];
    let (listed, passed) = (entries(&all), none_passed(&all));
    for (returned, respelled) in [("a.Σ", false), ("a.σ", true), ("a.ς", true), ("a.ΤΕΣ", true), ("a.ΤΕΣ.gz", true)] {
        assert_eq!(passed.answered_type(returned, None, None, &all, &listed, 1), Some(0), "{returned} typed with Zip chosen");
        assert_eq!(passed.completed(returned, returned, false, &all, &listed, 0), None, "{returned} has the whole extension");
        assert_eq!(passed.has_extension_respelled(returned, &all[0]), respelled, "{returned}");
    }
}

/// The panel opens on the type of an extension in another spelling or in accented or Greek capitals, and a choice
/// replaces or keeps that extension whole. One it adds is spelled as the filter has it.
#[trial]
fn a_choice_finds_an_extension_in_another_spelling() {
    for (ext, name) in [("τες.gz", "backup.ΤΕΣ.gz"), ("rés.gz", "backup.RE\u{301}S.gz"), ("re\u{301}s.gz", "backup.RÉS.GZ")] {
        let all = [Filter::new("Zip", &["zip"]), Filter::new("Gzip", &["gz"]), Filter::new("Archive", &[ext])];
        let listed = entries(&all);
        assert_eq!(initial(name, &all, &listed, composed), 2, "{name}");
        for (at, expected) in [(0, "backup.zip"), (1, "backup.gz"), (2, name)] {
            assert_eq!(renamed(name, &all[at], &all, composed), expected, "{name}");
        }

        let mut passed = none_passed(&all);
        let kept = choose(name, &all, &listed, 2, &passed, |_, _| {}).expect("a position of the menu");
        assert_eq!((kept.name.as_str(), kept.passing, kept.bare.as_str()), (name, None, "backup"));
        // The sheet changes only the part after the last dot, for Zip and back.
        let part = stem(name, "gz");
        let mut field = name.to_owned();
        for (at, shown, given_name, completed) in
            [(0, format!("{part}.zip"), "backup.zip".to_owned(), Some("backup.zip")), (2, format!("{part}.gz"), format!("backup.{ext}"), None)]
        {
            let given = choose(&field, &all, &listed, at, &passed, |_, _| {}).expect("a position of the menu");
            assert_eq!((&given.name, &given.shown), (&given_name, &shown), "{name} as {at}");
            passed.add(&given);
            assert_eq!(passed.completed(&shown, &shown, false, &all, &listed, at).as_deref(), completed, "{shown}");
            field = shown;
        }
    }

    let all = [Filter::new("Zip", &["zip"]), Filter::new("Archive", &["tar.rés"])];
    assert_eq!(renamed("backup.RÉS", &all[0], &all, composed), "backup.zip", "the last part of `tar.rés`");

    // The sheet counts two spellings of the last part as one type.
    let all = [Filter::new("Results", &["rés"]), Filter::new("Archive", &["tar.re\u{301}s"])];
    assert!(choose("a.rés", &all, &entries(&all), 1, &none_passed(&all), |_, _| {}).is_some_and(|given| given.passing.is_some()));

    // The panel added the extension in another spelling to a name passed through.
    let all = [Filter::new("Results", &["rés"]), Filter::new("Zip", &["zip"])];
    let mut passed = none_passed(&all);
    passed.add(&choose("logo", &all, &entries(&all), 0, &passed, |_, _| {}).expect("a position of the menu"));
    let left = format!("logo.{PASSING}.RE\u{301}S");
    assert!(passed.stopped_half_way(&left, &left));
}

/// Between extensions with the same last part the name passes through another, which has none of the old extension left;
/// a choice that finds that one in the field builds on the name before it.
#[trial]
fn a_compound_extension_passes_through_another_name() {
    let all = archives();
    let choose = |name: &str, at: usize, passed: &Passed| choose(name, &all, &entries(&all), at, passed, |_, _| {}).expect("a position of the menu");
    let mut passed = none_passed(&all);
    let passing = format!("backup.{PASSING}");
    for (name, at, expected) in [("backup.tar.gz", 0, "backup.gz"), ("backup.gz", 1, "backup.tar.gz")] {
        let given = choose(name, at, &passed);
        assert_eq!((given.name.as_str(), given.passing.as_deref()), (expected, Some(passing.as_str())), "{name}");
        passed.add(&given);
    }
    assert_eq!(choose("backup.tar.gz", 2, &passed).passing, None, "`gz` and `zip` have two types");
    // The sheet shows the third for the first: it changes only the last part of `backup.tar.gz`.
    for left in [passing.clone(), format!("{passing}.gz"), format!("backup.tar.{PASSING}")] {
        assert_eq!(choose(&left, 2, &passed).name, "backup.zip", "{left}");
        assert!(passed.stopped_half_way(&left, &left), "{left}");
    }
    // A later choice shows the same passing name for `backup.tar`.
    let given = choose("backup.tar", 0, &passed);
    passed.add(&given);
    assert_eq!(choose(&format!("backup.tar.{PASSING}"), 2, &passed).name, "backup.tar.zip");
    // The extension is added to a name that then reads as another type's.
    assert_eq!(choose("backup.tar", 0, &none_passed(&all)).passing, Some(format!("backup.tar.{PASSING}")));
}

/// A Save sheet on screen as macOS 27.3 takes names: one whose extension has the system type of the file is dropped.
/// Extensions share a type as [`share_a_type`] says.
struct Sheet {
    shown: String,
    /// What the panel's name field reads: the last name set, also one the sheet dropped.
    field: String,
    /// The extension the file has the type of: the shown name's, or the type's chosen first for a name without one.
    file: String,
    allowed: Vec<String>,
    passed: Passed,
}

/// No passing name yet, on a panel for `filters`, with one spelling for a composed and a decomposed `é`.
fn none_passed(filters: &[Filter]) -> Passed {
    Passed::new(allowed(filters, &entries(filters), 0), composed, share_a_type)
}

/// One spelling for a composed and a decomposed `é` or `É`, and for `/` and `:`.
fn composed(name: &str) -> String {
    name.replace(':', "/").replace("e\u{301}", "é").replace("E\u{301}", "É")
}

/// Whether two extensions have one system type: `svg` and `svgz` do, as do `jpg` and `jpeg`.
fn share_a_type(a: &str, b: &str) -> bool {
    a == b || [["svg", "svgz"], ["jpg", "jpeg"]].iter().any(|shared| shared.contains(&a) && shared.contains(&b))
}

impl Sheet {
    fn new(name: &str, file: &str, filters: &[Filter]) -> Self {
        Self { shown: name.to_owned(), field: name.to_owned(), file: file.to_owned(), allowed: Vec::new(), passed: none_passed(filters) }
    }

    fn choose(&mut self, filters: &[Filter], at: usize) -> Option<String> {
        let given = choose(&self.field.clone(), filters, &entries(filters), at, &self.passed, |allowed, name| {
            self.allowed = allowed.to_vec();
            self.field = name.to_owned();
            if let Some(ext) = extension(name).filter(|ext| !share_a_type(ext, &self.file)) {
                self.shown = name.to_owned();
                self.file = ext;
            }
        })?;
        self.passed.add(&given);
        Some(given.name)
    }
}

/// Two types whose extensions share a system type rename the file in both directions, from a third type too, and the
/// extension a name passes through is neither shown nor allowed afterwards.
#[trial]
fn types_that_share_a_system_type_rename_the_file() {
    let all = [Filter::new("Drawing", &["ai"]), Filter::new("SVG", &["svg"]), Filter::new("SVG Compressed", &["svgz"])];
    for (opened, file, choices) in [
        ("art.svg", "svg", &[(2, "art.svgz"), (1, "art.svg")][..]),
        ("art.svgz", "svgz", &[(1, "art.svg"), (0, "art.ai"), (2, "art.svgz")]),
        ("v1.2", "ai", &[(1, "v1.2.svg"), (2, "v1.2.svgz")]),
        // The sheet counts a name without a listed extension as the type chosen before.
        ("logo", "svg", &[(2, "logo.svgz")]),
        ("art.v2", "svgz", &[(1, "art.v2.svg")]),
    ] {
        let mut sheet = Sheet::new(opened, file, &all);
        for &(at, expected) in choices {
            assert_eq!(sheet.choose(&all, at).as_deref(), Some(expected), "{opened}");
            assert_eq!(sheet.shown, expected, "{opened}");
            assert_eq!(sheet.allowed, allowed(&all, &entries(&all), at), "{opened}");
        }
    }
}

/// A choice that keeps the name, or gives it an extension of another system type, gives the panel one name; a position
/// the menu doesn't have, none. A name between two extensions of one system type is passed through another.
#[trial]
fn a_name_passes_through_another_only_within_a_system_type() {
    let all = [Filter::new("Drawing", &["ai"]), Filter::new("SVG", &["svg"]), Filter::new("SVG Compressed", &["svgz"])];
    let given = |name: &str, at: usize| {
        let mut given = Vec::new();
        let answer = choose(name, &all, &entries(&all), at, &none_passed(&all), |_, name| given.push(name.to_owned()));
        let answered: Vec<String> = answer.into_iter().flat_map(|answer| answer.passing.into_iter().chain([answer.name])).collect();
        assert_eq!(answered, given, "the answer has the names the panel was given");
        given
    };
    assert_eq!(given("art.svg", 1), ["art.svg"], "kept");
    assert_eq!(given("", 1), [""]);
    assert_eq!(given("art.svg", 0), ["art.ai"], "another system type");
    assert!(given("art.svg", 9).is_empty());
    let through = given("art.svg", 2);
    assert_eq!((through.len(), through[1].as_str()), (2, "art.svgz"));
}

/// A panel after `choices` (the text of its name field and the menu position chosen): the names the last one gave, and
/// every passing name so far.
fn after(choices: &[(&str, usize)]) -> (Given, Passed) {
    let all = [Filter::new("SVG", &["svg"]), Filter::new("SVG Compressed", &["svgz"])];
    let mut passed = none_passed(&all);
    let mut last = None;
    for &(field, at) in choices {
        let given = choose(field, &all, &entries(&all), at, &passed, |_, _| {}).expect("a position of the menu");
        passed.add(&given);
        last = Some(given);
    }
    (last.expect("a choice"), passed)
}

/// A name that kept the extension a choice passed it through is refused, whatever the field reads and the panel added.
#[trial]
fn a_name_the_menu_passed_through_is_refused() {
    let (choice, passed) = after(&[("art.svg", 1)]);
    let passing = choice.passing.expect("a name passed through");
    for (returned, field) in [
        (passing.clone(), "art.svgz"),
        (format!("{passing}.svgz"), "art.svgz"),
        (passing.to_ascii_uppercase(), "art.svgz"),
        // The field shows the passing name.
        (passing.clone(), passing.as_str()),
        (format!("{passing}.svgz"), &passing),
        // The field shows it with an extension the panel added; the same name typed by the user is refused too.
        (format!("{passing}.svgz"), &format!("{passing}.svgz")),
        // The user typed a name without an extension.
        (format!("logo.{PASSING}"), "logo"),
        // The user typed the extension once and the panel added it again.
        (format!("logo.{PASSING}.{PASSING}"), &format!("logo.{PASSING}")),
    ] {
        assert!(passed.stopped_half_way(&returned, field), "{returned} with {field} in the field");
    }
    assert!(!passed.stopped_half_way("art.svgz", "art.svgz"));

    // The same format chosen again passes through no name, and the earlier one still counts.
    let (again, passed) = after(&[("art.svg", 1), ("art.svgz", 1)]);
    assert!(again.passing.is_none() && passed.stopped_half_way(&passing, "art.svgz"));
}

/// The name a refused Save goes on with is the one the user gave, with the chosen type's extension: never a passing name.
#[trial]
fn a_refused_name_becomes_the_one_the_file_was_to_have() {
    let all = [Filter::new("SVG", &["svg"]), Filter::new("SVG Compressed", &["svgz"])];
    let (choice, passed) = after(&[("art.svg", 1)]);
    let passing = choice.passing.expect("a name passed through");
    for (field, expected) in [
        ("art.svgz", "art.svgz".to_owned()),
        (passing.as_str(), "art.svgz".to_owned()),
        (&format!("{passing}.svgz"), "art.svgz".to_owned()),
        ("logo", "logo.svgz".to_owned()),
        (&format!("logo.{PASSING}"), format!("logo.{PASSING}.svgz")),
    ] {
        assert_eq!(chosen_name(field, &all, &entries(&all), 1, &passed), Some(expected), "{field}");
    }
    assert_eq!(chosen_name("logo", &all, &entries(&all), 2, &passed), None, "a position the menu doesn't have");

    // The sheet changed only the last part of `tar.gz`: the name goes on as the choice gave it.
    let all = archives();
    let mut passed = none_passed(&all);
    let given = choose("backup.tar.gz", &all, &entries(&all), 2, &passed, |_, _| {}).expect("a position of the menu");
    passed.add(&given);
    for field in ["backup.tar.zip", "backup.zip"] {
        assert_eq!(chosen_name(field, &all, &entries(&all), 2, &passed).as_deref(), Some("backup.zip"), "{field}");
    }
}

/// The save flow finds the chosen type's extension on a refused name, whatever spelling the user typed it in, so it adds
/// none after it.
#[trial]
fn a_refused_name_has_its_extension_as_listed() {
    let all = [Filter::new("Results", &["rés.gz", "rés"]), Filter::new("Zip", &["zip"])];
    let passed = none_passed(&all);
    for (field, expected) in [
        ("backup.RÉS", "backup.rés"),
        ("Cafe\u{301}.re\u{301}s.GZ", "Cafe\u{301}.rés.gz"),
        // The save flow ignores ASCII case, so this name stays.
        ("backup.rés.GZ", "backup.rés.GZ"),
        ("backup.zip", "backup.rés.gz"),
        ("backup.v2", "backup.v2.rés.gz"),
    ] {
        let name = refused_name(field, &all, &entries(&all), 0, &passed).expect("a position of the menu");
        assert_eq!(name, expected, "{field}");
        assert!(all[0].extensions.iter().any(|ext| ends_with_extension(&name, ext)), "{name}");
    }
    assert_eq!(refused_name("backup", &all, &entries(&all), 2, &passed), None, "a position the menu doesn't have");
}

/// `/` in the field is `:` on disk, and either name may have its accented letters decomposed.
#[trial]
fn a_passing_name_is_refused_in_another_spelling() {
    let (_, passed) = after(&[("café 1/2.svg", 1)]);
    let returned = format!("cafe\u{301} 1:2.{PASSING}");
    assert!(passed.stopped_half_way(&returned, "café 1/2.svgz"));
    assert!(passed.stopped_half_way(&returned, &format!("cafe\u{301} 1/2.{PASSING}")), "the field's own spelling changed");
    // The name had its letters decomposed when the choice was made.
    let (_, passed) = after(&[("cafe\u{301}.svg", 1)]);
    let composed = format!("café.{PASSING}");
    assert!(passed.stopped_half_way(&composed, &composed));
}

/// The panel may add the system's extension for a type (`jpeg`) where the app lists another one of it (`jpg`).
#[trial]
fn a_passing_name_is_refused_with_another_extension_of_an_allowed_type() {
    let all = [Filter::new("Drawing", &["ai"]), Filter::new("Picture", &["jpg"])];
    let mut passed = none_passed(&all);
    let first = choose("logo", &all, &entries(&all), 1, &passed, |_, _| {}).expect("a position of the menu");
    passed.add(&first);
    let left = format!("{}.jpeg", first.passing.expect("a name passed through"));
    assert!(passed.stopped_half_way(&left, &left));
    let second = choose(&left, &all, &entries(&all), 0, &passed, |_, _| {}).expect("a position of the menu");
    assert_eq!(second.name, "logo.ai");
    // `png` is no allowed type's, so the user typed the name.
    let typed = left.replace(".jpeg", ".png");
    assert!(!passed.stopped_half_way(&typed, &typed));
}

/// A name the user typed with the extension choices pass through is saved, before and after a choice.
#[trial]
fn a_typed_name_with_the_passing_extension_is_saved() {
    let (_, passed) = after(&[("art.svg", 1)]);
    for typed in [format!("art.{PASSING}.final.svg"), format!("logo.{PASSING}")] {
        assert!(!passed.stopped_half_way(&typed, &typed), "{typed}");
    }
    // The file the panel opened with has the extension: a choice keeps it in the name.
    let opened = format!("art.{PASSING}.svg");
    let (choice, passed) = after(&[(&opened, 1)]);
    assert_eq!(choice.name, format!("art.{PASSING}.svgz"));
    assert!(!passed.stopped_half_way(&choice.name, &choice.name));
    assert!(passed.stopped_half_way(&choice.passing.expect("a name passed through"), &choice.name));
    // No choice was made, or it renamed nothing.
    assert!(!none_passed(&filters()).stopped_half_way(&opened, "art"));
    assert!(!after(&[(&opened, 0)]).1.stopped_half_way(&opened, &opened));
}

/// A choice that finds the passing name of an earlier one in the field puts its own extension in that one's place, and
/// one the user typed with the same extension keeps it.
#[trial]
fn a_choice_does_not_build_on_a_passing_name() {
    let (first, _) = after(&[("art.v2.svg", 1)]);
    let passing = first.passing.expect("a name passed through");
    for left in [passing.clone(), format!("{passing}.svgz")] {
        let (second, passed) = after(&[("art.v2.svg", 1), (&left, 0)]);
        assert_eq!(second.name, "art.v2.svg", "{left}");
        assert!(passed.stopped_half_way(&passing, &second.name), "{left}");
    }
    assert_eq!(after(&[("art.svg", 1), (&format!("logo.{PASSING}"), 0)]).0.name, format!("logo.{PASSING}.svg"));
}

/// The chosen type's extension comes first, so AppKit adds it to a bare name; the others stay allowed.
#[trial]
fn the_chosen_type_is_allowed_first() {
    let all = filters();
    let listed = entries(&all);
    assert_eq!(allowed(&all, &listed, 0), ["doc", "ai", "jpg", "jpeg"]);
    assert_eq!(allowed(&all, &listed, 1), ["ai", "doc", "jpg", "jpeg"]);
    assert_eq!(allowed(&all, &listed, 2), ["jpg", "jpeg", "doc", "ai"]);
}

/// A Save without a Format menu allows what rfd's panel allowed: every extension of its one type (or of each type when
/// none has an extension other than `*`), once each; any file when there is no type, a type allows every file, or no
/// type has an extension.
#[trial]
fn a_save_without_a_menu_allows_its_types_extensions_or_any_file() {
    assert_eq!(plain_allowed(&[]), None, "no type: any file");
    assert_eq!(plain_allowed(&[Filter::new("PDF", &["pdf"])]), Some(vec!["pdf".to_owned()]));
    assert_eq!(
        plain_allowed(&[Filter::new("Picture", &["jpg", ".JPEG", "jpg"])]),
        Some(vec!["jpg".to_owned(), "jpeg".to_owned()]),
        "one named type with several extensions"
    );
    assert_eq!(plain_allowed(&[Filter::new("All files", &["*"])]), None, "a wildcard allows any file");
    assert_eq!(plain_allowed(&[Filter::new("PDF", &["pdf"]), Filter::new("All files", &["*"])]), None);
    assert_eq!(plain_allowed(&[Filter::new("Any", &[])]), None, "a type without an extension allows any file");
    // Two types with extensions get the menu instead; this helper is not used for them.
    assert_eq!(entries(&[Filter::new("PDF", &["pdf"]), Filter::new("PNG", &["png"])]).len(), 2);
}
