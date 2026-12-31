use super::*;

fn spacing(advance: i32, left: i32, right: i32) -> Spacing {
    Spacing { advance, left, right }
}

fn measured() -> BTreeMap<String, Spacing> {
    BTreeMap::from([("A".into(), spacing(600, 50, 50)), ("B".into(), spacing(800, 100, 100)), ("C".into(), spacing(450, 25, 75))])
}

#[test]
fn sidebearing_links_preserve_ink_width_and_the_unlinked_side() -> Result<(), Error> {
    let base = measured();
    let links = BTreeMap::from([("A".into(), Links { left: Some(Link::new("B", Metric::Left)), ..Default::default() })]);
    let result = resolve(&base, &links)?;
    assert_eq!(result["A"], spacing(650, 100, 50));
    assert_eq!(result["B"], base["B"]);
    assert_eq!(base["A"], spacing(600, 50, 50));
    Ok(())
}

#[test]
fn cycle_diagnostics_name_a_member_instead_of_a_blocked_dependent() {
    let base = measured();
    let links = BTreeMap::from([
        ("A".into(), Links { advance: Some(Link::new("B", Metric::Advance)), ..Default::default() }),
        ("B".into(), Links { advance: Some(Link::new("C", Metric::Advance)), ..Default::default() }),
        ("C".into(), Links { advance: Some(Link::new("B", Metric::Advance)), ..Default::default() }),
    ]);
    assert_eq!(resolve(&base, &links), Err(Error::Cycle("B".into(), Metric::Advance)));
}
#[test]
fn independent_links_derive_the_third_metric() -> Result<(), Error> {
    let base = measured();
    let links = BTreeMap::from([(
        "A".into(),
        Links { advance: Some(Link::new("B", Metric::Advance)), right: Some(Link::new("C", Metric::Right)), ..Default::default() },
    )]);
    assert_eq!(resolve(&base, &links)?["A"], spacing(800, 225, 75));
    let links = BTreeMap::from([(
        "A".into(),
        Links { left: Some(Link::new("B", Metric::Left)), right: Some(Link::new("C", Metric::Right)), ..Default::default() },
    )]);
    assert_eq!(resolve(&base, &links)?["A"], spacing(675, 100, 75));
    let links = BTreeMap::from([("A".into(), Links { advance: Some(Link::new("C", Metric::Advance)), ..Default::default() })]);
    assert_eq!(resolve(&base, &links)?["A"], spacing(450, 50, -100));
    Ok(())
}

#[test]
fn chained_mirrored_and_adjusted_links_use_resolved_values() -> Result<(), Error> {
    let base = measured();
    let links = BTreeMap::from([
        ("A".into(), Links { left: Some(Link::new("B", Metric::Right)), ..Default::default() }),
        ("B".into(), Links { right: Some(Link { glyph: "C".into(), metric: Metric::Left, scale: 1.5, offset: 10.0 }), ..Default::default() }),
        ("C".into(), Links { right: Some(Link::new("C", Metric::Left)), ..Default::default() }),
    ]);
    let result = resolve(&base, &links)?;
    assert_eq!(result["C"], spacing(400, 25, 25));
    assert_eq!(result["B"], spacing(748, 100, 48));
    assert_eq!(result["A"], spacing(598, 48, 50));
    Ok(())
}

#[test]
fn unknown_cycles_and_inconsistent_triples_are_atomic_errors() {
    let base = measured();
    let unknown = BTreeMap::from([("A".into(), Links { left: Some(Link::new("missing", Metric::Left)), ..Default::default() })]);
    assert_eq!(resolve(&base, &unknown), Err(Error::UnknownGlyph("missing".into())));
    let cycle = BTreeMap::from([
        ("A".into(), Links { advance: Some(Link::new("B", Metric::Advance)), ..Default::default() }),
        ("B".into(), Links { advance: Some(Link::new("A", Metric::Advance)), ..Default::default() }),
    ]);
    assert!(matches!(resolve(&base, &cycle), Err(Error::Cycle(_, _))));
    // The right bearing depends on the advance, so a link from the advance to it is also cyclic.
    let derived_cycle = BTreeMap::from([("A".into(), Links { advance: Some(Link::new("A", Metric::Right)), ..Default::default() })]);
    assert!(matches!(resolve(&base, &derived_cycle), Err(Error::Cycle(_, _))));
    let three = BTreeMap::from([(
        "A".into(),
        Links {
            advance: Some(Link::new("B", Metric::Advance)),
            left: Some(Link::new("B", Metric::Left)),
            right: Some(Link::new("B", Metric::Right)),
        },
    )]);
    assert_eq!(resolve(&base, &three), Err(Error::Inconsistent("A".into())));
    assert_eq!(base["A"], spacing(600, 50, 50));
}

#[test]
fn invalid_values_do_not_saturate_or_wrap() {
    let base = measured();
    for scale in [f64::INFINITY, f64::NAN, f64::from(i32::MAX)] {
        let links = BTreeMap::from([(
            "A".into(),
            Links { advance: Some(Link { glyph: "B".into(), metric: Metric::Advance, scale, offset: 0.0 }), ..Default::default() },
        )]);
        assert_eq!(resolve(&base, &links), Err(Error::InvalidLink("A".into(), Metric::Advance)));
    }
    let bad = BTreeMap::from([("bad".into(), spacing(10, 9, 9))]);
    assert_eq!(resolve(&bad, &BTreeMap::new()), Err(Error::InvalidSpacing("bad".into())));
}

#[test]
fn deep_dependency_chains_are_iterative() -> Result<(), Error> {
    let mut base = BTreeMap::new();
    let mut links = BTreeMap::new();
    for index in 0..10_000 {
        let name = format!("glyph{index}");
        base.insert(name.clone(), spacing(500, 20, 30));
        if index > 0 {
            links.insert(name, Links { left: Some(Link::new(format!("glyph{}", index - 1), Metric::Left)), ..Default::default() });
        }
    }
    assert_eq!(resolve(&base, &links)?["glyph9999"], spacing(500, 20, 30));
    Ok(())
}
