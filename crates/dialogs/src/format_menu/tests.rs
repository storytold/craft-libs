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
        assert_eq!(initial(name, &all, &listed), at, "{name}");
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
        assert_eq!(renamed(name, drawing, &all), expected, "{name}");
    }
    assert_eq!(renamed("photo.jpeg", &all[2], &all), "photo.jpeg", "a second extension of the chosen type stays");
}

/// A sequence of choices (A to B to C) ends with C's extension, and back to A gives A's.
#[trial]
fn each_choice_follows_the_previous_one() {
    let all = filters();
    let mut name = "Untitled-1.doc".to_owned();
    for (at, ext) in [(1, "ai"), (2, "jpg"), (0, "doc")] {
        name = renamed(&name, &all[at], &all);
        assert_eq!(Path::new(&name).extension().and_then(|e| e.to_str()), Some(ext));
        assert_eq!(Path::new(&name).file_stem().and_then(|e| e.to_str()), Some("Untitled-1"));
    }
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
    Passed::new(allowed(filters, &entries(filters), 0), |name| name.replace("e\u{301}", "é"), share_a_type)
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
