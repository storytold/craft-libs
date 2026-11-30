use crate::java_class::parse;
use crate::test_support::java::hello_class;

/// A truncated member (field/method) attribute table must not be silently swallowed.
#[test]
fn truncated_member_attribute_table_reports_a_warning() {
    let data = hello_class();
    let mut saw = false;
    for end in 0..data.len() {
        if let Ok(class) = parse(&data[..end])
            && class
                .warnings
                .iter()
                .any(|w| w.contains("field attribute table") || w.contains("method attribute table") || w.contains("Code attribute table"))
        {
            saw = true;
            break;
        }
    }
    assert!(saw, "expected some prefix to report a truncated attribute table");
}

/// The complete class still reports no truncation warning.
#[test]
fn complete_member_attribute_tables_are_accepted() {
    let data = hello_class();
    let class = parse(&data).unwrap();
    assert!(class.warnings.is_empty());
}
