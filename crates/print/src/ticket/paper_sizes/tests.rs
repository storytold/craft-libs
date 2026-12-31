use std::cell::Cell;

use craft_ui::testing::trial;

use super::super::NS_PSK;
use super::*;

/// A document of `root` type holding `body`, with a vendor namespace `v`.
fn document(root: &str, body: &str) -> String {
    format!(
        r#"<f:{root} xmlns:f="{NS_PSF}" xmlns:k="{NS_PSK}" xmlns:v="urn:vendor" xmlns:xsi="{NS_XSI}" xmlns:xsd="{NS_XSD}" version="1">{body}</f:{root}>"#
    )
}

/// Capabilities whose papers are `options`.
fn capabilities(options: &str) -> String {
    document("PrintCapabilities", &format!(r#"<f:Feature name="k:PageMediaSize">{options}</f:Feature>"#))
}

/// A scored property holding `value`.
fn value(name: &str, value: &str) -> String {
    format!(r#"<f:ScoredProperty name="k:{name}"><f:Value xsi:type="xsd:integer">{value}</f:Value></f:ScoredProperty>"#)
}

/// A scored property that refers to the parameter `PageMediaSize{name}`, as drivers name them.
fn reference(name: &str) -> String {
    format!(r#"<f:ScoredProperty name="k:{name}"><f:ParameterRef name="k:PageMediaSize{name}"/></f:ScoredProperty>"#)
}

fn option(name: &str, label: &str, sides: &str) -> String {
    format!(
        r#"<f:Option name="{name}"><f:Property name="k:DisplayName"><f:Value xsi:type="xsd:string">{label}</f:Value></f:Property>{sides}</f:Option>"#
    )
}

/// A paper of a fixed size.
fn sheet(name: &str, label: &str, width: &str, height: &str) -> String {
    option(name, label, &(value("MediaSizeWidth", width) + &value("MediaSizeHeight", height)))
}

/// A ticket that chooses `option` and sets the parameters `PageMediaSize{name}` to these values.
fn ticket(option: &str, parameters: &[(&str, &str)]) -> String {
    let parameters: String = parameters
        .iter()
        .map(|(name, value)| format!(r#"<f:ParameterInit name="k:PageMediaSize{name}"><f:Value>{value}</f:Value></f:ParameterInit>"#))
        .collect();
    document("PrintTicket", &format!(r#"<f:Feature name="k:PageMediaSize">{option}</f:Feature>{parameters}"#))
}

fn custom() -> String {
    option("k:CustomMediaSize", "User Defined Size", &(reference("MediaSizeWidth") + &reference("MediaSizeHeight")))
}

fn postscript_custom() -> String {
    option("k:PSCustomMediaSize", "PostScript Custom Page Size", &(reference("PSWidth") + &reference("PSHeight") + &reference("PSWidthOffset")))
}

/// The parameter definitions of [`custom`], whose defaults are the smallest sheet the driver takes.
fn smallest() -> String {
    ["MediaSizeWidth", "MediaSizeHeight"]
        .map(|name| format!(r#"<f:ParameterDef name="k:PageMediaSize{name}"><f:Property name="f:DefaultValue"><f:Value>1270</f:Value></f:Property></f:ParameterDef>"#))
        .concat()
}

/// The key, sides and custom flag of each size listed from `options` with this default ticket.
fn listed_from(options: &str, ticket: Option<String>) -> Vec<(String, u32, u32, bool)> {
    paper_sizes(&capabilities(options), || ticket).unwrap().into_iter().map(|p| (p.key, p.width, p.height, p.custom)).collect()
}

/// Fails when the size comes from the parameter's own default (1270) or the option is dropped.
#[trial]
fn a_custom_size_is_listed_at_the_size_the_default_ticket_sets() {
    let capabilities = document("PrintCapabilities", &(smallest() + &format!(r#"<f:Feature name="k:PageMediaSize">{}</f:Feature>"#, custom())));
    let set = ticket(&custom(), &[("MediaSizeWidth", "103886"), ("MediaSizeHeight", " 76200 ")]);
    let sizes = paper_sizes(&capabilities, || Some(set)).unwrap();
    let expected = WindowsPaperSize { key: "CustomMediaSize".into(), name: "User Defined Size".into(), width: 103_886, height: 76_200, custom: true };
    assert_eq!(sizes, [expected]);
}

/// Fails when only `MediaSizeWidth` and `MediaSizeHeight` are read, in the option or in the ticket.
#[trial]
fn a_postscript_custom_size_is_listed_at_its_own_width_and_height() {
    let set = ticket(&postscript_custom(), &[("PSWidth", "612000"), ("PSHeight", "254000"), ("PSWidthOffset", "0")]);
    assert_eq!(listed_from(&postscript_custom(), Some(set)), [("PSCustomMediaSize".into(), 612_000, 254_000, true)]);
}

/// Fails when a PostScript height parameter is treated as a missing side of a standard paper.
#[trial]
fn a_standard_paper_with_a_postscript_height_parameter_takes_the_ticket_size() {
    let a4 = option("k:ISOA4", "A4", &(value("MediaSizeWidth", "210000") + &reference("PSHeight")));
    assert!(listed_from(&a4, None).is_empty());
    let set = ticket(&a4, &[("PSHeight", "250000")]);
    assert_eq!(listed_from(&a4, Some(set)), [("ISOA4".into(), 210_000, 250_000, true)]);
}

/// Fails when a custom size the ticket does not choose is dropped or takes the parameter's default.
#[trial]
fn a_custom_size_the_ticket_does_not_choose_has_the_size_of_the_paper_it_does() {
    let letter = ticket(&sheet("k:NorthAmericaLetter", "Letter", "215900", "279400"), &[]);
    let sizes = listed_from(&(custom() + &postscript_custom()), Some(letter));
    assert_eq!(sizes, [("CustomMediaSize".into(), 215_900, 279_400, true), ("PSCustomMediaSize".into(), 215_900, 279_400, true)]);
}

/// Fails when an unanswered ticket or a side of zero, below zero or with no value gives a size.
#[trial]
fn a_custom_size_with_no_size_set_is_left_out_and_the_other_sizes_stay() {
    let options = custom() + &sheet("k:ISOA4", "A4", "210000", "297000");
    let a4 = [("ISOA4".to_string(), 210_000, 297_000, false)];
    assert_eq!(listed_from(&options, None), a4, "no ticket");
    assert_eq!(listed_from(&options, Some("not XML".into())), a4, "an unreadable ticket");
    for height in ["0", "-76200", "", "5080001", "99999999999"] {
        let set = ticket(&custom(), &[("MediaSizeWidth", "103886"), ("MediaSizeHeight", height)]);
        assert_eq!(listed_from(&options, Some(set)), a4, "a height of {height:?}");
    }
    assert_eq!(listed_from(&options, Some(ticket(&custom(), &[("MediaSizeWidth", "103886")]))), a4, "a height never set");
}

/// Fails when a roll's fixed width is replaced by the width of another paper.
#[trial]
fn a_roll_with_one_fixed_side_is_listed_only_when_the_ticket_is_for_that_width() {
    let roll = option("v:Roll62", "62 mm", &(value("MediaSizeWidth", "62000") + &reference("MediaSizeHeight")));
    let a4 = ticket(&sheet("k:ISOA4", "A4", "210000", "297000"), &[]);
    assert!(listed_from(&roll, Some(a4)).is_empty());
    let cut = ticket(&roll, &[("MediaSizeHeight", "100000")]);
    assert_eq!(listed_from(&roll, Some(cut)), [("Roll62".into(), 62_000, 100_000, true)]);
}

/// Fails when a roll's fixed side is compared with the ticket's before it is checked itself: a side
/// of zero or over 200 inches is within the tolerance of a ticket's side that is neither.
#[trial]
fn a_roll_whose_fixed_side_is_no_listed_size_is_left_out() {
    for (fixed, set) in [("5080001", "5080000"), ("0", "250")] {
        let wide = option("v:Roll", "Roll", &(value("MediaSizeWidth", fixed) + &reference("MediaSizeHeight")));
        let tall = option("v:Roll", "Roll", &(reference("MediaSizeWidth") + &value("MediaSizeHeight", fixed)));
        let sized = |width, height| ticket(&custom(), &[("MediaSizeWidth", width), ("MediaSizeHeight", height)]);
        assert!(listed_from(&wide, Some(sized(set, "100000"))).is_empty(), "a width of {fixed}");
        assert!(listed_from(&tall, Some(sized("100000", set))).is_empty(), "a height of {fixed}");
        // The ticket's own size is one that is listed.
        assert_eq!(listed_from(&custom(), Some(sized(set, "100000"))).len(), 1, "a ticket {set} wide");
    }
}

/// Fails when a roll's fixed side must equal the ticket's to the micrometre.
#[trial]
fn a_roll_whose_fixed_side_rounds_differently_in_the_ticket_is_listed() {
    let roll = option("v:Roll62", "62 mm", &(value("MediaSizeWidth", "62000") + &reference("MediaSizeHeight")));
    let sized = |width| ticket(&custom(), &[("MediaSizeWidth", width), ("MediaSizeHeight", "100000")]);
    assert_eq!(listed_from(&roll, Some(sized("61750"))), [("Roll62".into(), 61_750, 100_000, true)]);
    assert!(listed_from(&roll, Some(sized("61749"))).is_empty());
}

/// Fails when the 1 inch minimum of `printer_papers` applies, a repeated paper is merged, or an
/// option without two usable sides is listed.
#[trial]
fn small_and_repeated_sheets_are_listed_and_sheets_without_a_size_are_not() {
    let options = [
        sheet("v:Label", "Label 12 x 6 mm", "12000", "6000"),
        sheet("v:Label", "Label 12 x 6 mm", "12000", "6000"),
        sheet("v:Dot", "Dot", "1", "5080000"),
        sheet("v:Flat", "Flat", "0", "6000"),
        sheet("v:Negative", "Negative", "12000", "-1"),
        sheet("v:Banner", "Banner", "210000", "5080001"),
        sheet("v:Words", "Words", "wide", "6000"),
        option("v:Side", "Side", &value("MediaSizeWidth", "12000")),
        option("v:Nothing", "Nothing", ""),
    ]
    .concat();
    let label = ("Label".to_string(), 12_000, 6_000, false);
    assert_eq!(listed_from(&options, None), [label.clone(), label, ("Dot".into(), 1, 5_080_000, false)]);
}

/// Fails when a standard paper with one side is dropped, or is not turned the way the driver gives it.
#[trial]
fn a_standard_paper_with_one_side_is_listed_at_its_standard_size() {
    let letter = sheet("k:NorthAmericaLetter", "Letter", "215900", "279400");
    let listed = |a4: String| listed_from(&(letter.clone() + &a4), None).split_off(1);
    let (upright, turned) = ([("ISOA4".to_string(), 210_000, 297_000, false)], [("ISOA4".to_string(), 297_000, 210_000, false)]);
    assert_eq!(listed(sheet("k:ISOA4", "A4", "210000", "0")), upright);
    assert_eq!(listed(sheet("k:ISOA4", "A4 210 x 297 mm", "0", "297250")), upright, "a height within the tolerance");
    assert_eq!(listed(sheet("k:ISOA4", "A4", "297000", "0")), turned);
    assert_eq!(listed(sheet("k:ISOA4", "A4", "0", "210000")), turned);
    assert_eq!(listed(option("k:ISOA4", "A4", &value("MediaSizeWidth", "210000"))), upright, "the height is missing");
    assert_eq!(
        listed(format!(r#"<f:Option name="k:ISOA4">{}</f:Option>"#, value("MediaSizeWidth", "210000") + &value("MediaSizeHeight", "0"))),
        upright,
        "no display name"
    );
}

/// Fails when completing a one-sided paper changes the size of a paper with both sides.
#[trial]
fn a_paper_with_both_sides_keeps_its_size_when_another_is_completed() {
    let options = sheet("k:ISOA4", "A4", "210100", "297000") + &sheet("k:NorthAmericaLetter", "Letter", "215900", "0");
    assert_eq!(listed_from(&options, None), [("ISOA4".into(), 210_100, 297_000, false), ("NorthAmericaLetter".into(), 215_900, 279_400, false)]);
}

/// Fails when a roll whose height comes from the ticket prevents completion of a standard paper.
#[trial]
fn a_roll_with_a_ticket_height_does_not_hide_a_standard_paper_with_one_side() {
    let roll = option("k:Roll", "A4", &(value("MediaSizeWidth", "210000") + &reference("MediaSizeHeight")));
    let options = roll + &sheet("k:ISOA4", "A4", "210000", "0");
    assert_eq!(listed_from(&options, None), [("ISOA4".into(), 210_000, 297_000, false)]);
}

/// Fails when a paper with one side is listed although a job on that size would not print on it.
#[trial]
fn a_paper_with_one_side_that_is_not_the_standard_one_is_left_out() {
    for (name, label, width, height) in [
        ("k:ISOA4", "A4", "209749", "0"),
        // Within the tolerance of 210 mm, not of the 595.28 points a list in points gives for it.
        ("k:ISOA4", "A4", "209750", "0"),
        ("k:ISOA4", "A4 Extra", "210000", "0"),
        ("v:ISOA4", "A4", "210000", "0"),
        ("k:ISOA4", "A4", "0", "0"),
        ("k:ISOA4", "A4", "210000", "-1"),
        ("k:ISOA4", "A4", "210000", "wide"),
        ("k:ISOA4Rotated", "A4", "297000", "0"),
    ] {
        assert!(listed_from(&sheet(name, label, width, height), None).is_empty(), "{name} {label:?} {width} x {height}");
    }
    let parameter = option("k:ISOA4", "A4", &(value("MediaSizeWidth", "210000") + &reference("MediaSizeHeight")));
    assert!(listed_from(&parameter, None).is_empty(), "a height a ticket sets");
    let a4 = sheet("k:ISOA4", "A4", "210000", "0");
    let both = a4.clone() + &sheet("v:A4", "A4", "210000", "297000");
    assert_eq!(listed_from(&both, None), [("A4".into(), 210_000, 297_000, false)], "the driver's full A4 is the one a job takes");
    for twin in [a4.clone(), sheet("k:Other", "A4", "210000", "0"), sheet("k:Other", "A4", "210000", "wide")] {
        assert!(listed_from(&(a4.clone() + &twin), None).is_empty(), "a job can't tell it from {twin}");
    }
    let unprefixed = a4.replace(r#"name="k:ISOA4""#, &format!(r#"xmlns="{NS_PSK}" name="ISOA4""#));
    assert!(listed_from(&unprefixed, None).is_empty(), "a name a job reads in no namespace");
}

/// Fails when a paper is completed using a width a job cannot read, or a full paper is dropped
/// because its sides are typed as strings.
#[trial]
fn a_paper_with_one_side_is_completed_only_when_a_job_can_read_its_width() {
    let width = value("MediaSizeWidth", "210000");
    let a4 = [(String::from("ISOA4"), 210_000, 297_000, false)];
    let listed = |width: &str| listed_from(&option("k:ISOA4", "A4", width), None);
    assert_eq!(listed(&width), a4);
    assert!(listed(&width.replace("xsd:integer", "xsd:string")).is_empty(), "a width typed as a string");
    assert!(listed(&width.replace(r#" xsi:type="xsd:integer""#, "")).is_empty(), "a width with no type");
    let unprefixed = width.replace(r#"name="k:MediaSizeWidth""#, &format!(r#"xmlns="{NS_PSK}" name="MediaSizeWidth""#));
    assert!(listed(&unprefixed).is_empty(), "a width with an unprefixed property name");
    let full = sheet("k:ISOA4", "A4", "210000", "297000").replace("xsd:integer", "xsd:string");
    assert_eq!(listed_from(&full, None), a4);
}

/// Fails when an option that has both fixed sides is no longer read by its first width and height.
#[trial]
fn a_postscript_size_beside_fixed_sides_is_still_read_from_the_ticket() {
    let fixed = value("MediaSizeWidth", "210000") + &value("MediaSizeHeight", "297000");
    let options = option("k:PSCustomMediaSize", "Custom", &(reference("PSWidth") + &reference("PSHeight") + &fixed));
    let set = ticket(&postscript_custom(), &[("PSWidth", "612000"), ("PSHeight", "254000")]);
    assert_eq!(listed_from(&options, Some(set)), [("PSCustomMediaSize".into(), 612_000, 254_000, true)]);
}

/// Fails when papers that share their known side get each other's size.
#[trial]
fn standard_papers_that_share_their_known_side_are_told_apart_by_name() {
    let options = sheet("k:NorthAmericaLegal", "Legal", "215900", "0") + &sheet("k:NorthAmericaLetter", "Letter", "215900", "0");
    assert_eq!(
        listed_from(&options, None),
        [("NorthAmericaLegal".into(), 215_900, 355_600, false), ("NorthAmericaLetter".into(), 215_900, 279_400, false)]
    );
}

/// Fails when the list stops at the 256 sheets of `windows_paper_catalog`, or never stops.
#[trial]
fn a_long_list_is_read_past_256_sheets_up_to_the_limit() {
    let sheets = |count: usize| (0..count).map(|i| sheet(&format!("v:S{i}"), "Sheet", "210000", "297000")).collect::<String>();
    assert_eq!(listed_from(&sheets(400), None).last().unwrap().0, "S399");
    assert_eq!(listed_from(&sheets(MAX_SIZES + 1), None).len(), MAX_SIZES);
}

/// Fails when a driver without a custom size is asked for a ticket, or one with two is asked twice.
#[trial]
fn the_default_ticket_is_asked_for_once_and_only_for_a_custom_size() {
    let asked = |options: &str| {
        let count = Cell::new(0);
        paper_sizes(&capabilities(options), || {
            count.set(count.get() + 1);
            None
        })
        .unwrap();
        count.get()
    };
    assert_eq!(asked(&sheet("k:ISOA4", "A4", "210000", "297000")), 0);
    assert_eq!(asked(&(custom() + &postscript_custom())), 1);
}

/// Fails when a name keeps a line break or its full length, or a paper with no name gets a blank one.
#[trial]
fn a_paper_is_named_by_its_display_name_then_its_key_then_its_size() {
    let sides = value("MediaSizeWidth", "25400") + &value("MediaSizeHeight", "50800");
    let options = [
        option("v:Long", &"é".repeat(MAX_NAME + 1), &sides),
        option("v:Lines", " Two\nlines ", &sides),
        option("v:Separators", "Line\u{2028}and\u{2029}paragraph", &sides),
        option("v:Blank", "  ", &sides),
        format!("<f:Option>{sides}</f:Option>"),
    ]
    .concat();
    let sizes = paper_sizes(&capabilities(&options), || None).unwrap();
    let names: Vec<&str> = sizes.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["é".repeat(MAX_NAME).as_str(), "Two lines", "Line and paragraph", "Blank", "72.0 x 144.0 pt"]);
}

/// Fails when unreadable capabilities look like a driver that lists no papers.
#[trial]
fn unreadable_capabilities_are_not_an_empty_list() {
    assert_eq!(paper_sizes("", || None), None);
    assert_eq!(paper_sizes("<f:PrintCapabilities", || None), None);
    assert_eq!(paper_sizes(&capabilities(""), || None), Some(Vec::new()));
}
