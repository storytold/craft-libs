/// Metric-compatible candidates for a named family, in preference order.
///
/// Callers decide whether to substitute and which candidate is available after looking for the
/// requested family. This lookup does not change the catalog's own family or style matching.
pub fn metric_family_candidates(family: &str) -> &'static [&'static str] {
    const CANDIDATES: &[(&str, &[&str])] = &[
        ("Calibri", &["Carlito"]),
        ("Arial", &["Liberation Sans"]),
        ("Times New Roman", &["Liberation Serif"]),
        ("Courier New", &["Liberation Mono"]),
        ("Cambria", &["Caladea"]),
    ];
    let family = family.trim();
    CANDIDATES.iter().find_map(|(name, candidates)| name.eq_ignore_ascii_case(family).then_some(*candidates)).unwrap_or_default()
}
