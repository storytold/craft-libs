use crate::FormatError;
use crate::java_class::{Const, parse};
use crate::test_support::java::hello_class;

/// The fixture ends in a class attribute count and a single two-byte SourceFile attribute.
const CLASS_ATTRIBUTE_BYTES: usize = 10;

fn utf8_index(pool: &[Const], text: &str) -> u16 {
    let at = pool.iter().position(|c| matches!(c, Const::Utf8(s) if s == text)).unwrap();
    u16::try_from(at).unwrap()
}

/// Byte length of a `Code` attribute payload with no nested attributes.
fn code_payload_len(bytecode: usize, exceptions: usize) -> usize {
    2 + 2 + 4 + bytecode + 2 + 8 * exceptions + 2
}

/// Cuts inside the last field's attribute table: every report that survives carries the field
/// warning and keeps the fields read so far. Other cuts leave no method count to read.
#[test]
fn truncated_field_attribute_table_reports_a_field_warning() {
    let data = hello_class();
    let full = parse(&data).unwrap();
    let pool = &full.pool;
    let big = &full.fields[1];
    assert_eq!(big.name, "BIG");
    // access, name, descriptor, then the table: count 1, ConstantValue, length 2, value index.
    let mut record = vec![0x00, 0x19];
    for i in [utf8_index(pool, "BIG"), utf8_index(pool, "J"), 1, utf8_index(pool, "ConstantValue"), 0, 2] {
        record.extend_from_slice(&i.to_be_bytes());
    }
    let at = data.windows(record.len()).position(|w| w == record).unwrap();
    let table = at + 6;
    let mut reported = 0;
    for end in table..table + 10 {
        match parse(&data[..end]) {
            Ok(class) => {
                reported += 1;
                assert!(class.warnings.iter().any(|w| w == "field attribute table ended early"), "cut {}: {:?}", end - table, class.warnings);
                assert_eq!(class.fields.len(), 2, "cut {}", end - table);
                assert_eq!(class.fields[0].name, "count");
                assert_eq!(class.fields[1].name, "BIG");
                assert!(class.fields[1].constant_value.is_none());
            }
            Err(e) => assert!(matches!(&e, FormatError::Truncated(what) if what == "method count"), "cut {}: {e:?}", end - table),
        }
    }
    assert!(reported > 0, "no cut inside the field attribute table produced a report");
}

/// A cut right after the last method's attribute count keeps the earlier methods and their Code.
#[test]
fn truncated_method_attribute_table_reports_a_method_warning() {
    let data = hello_class();
    let full = parse(&data).unwrap();
    let last = full.methods.last().unwrap();
    assert_eq!(last.name, "guarded");
    let code = last.code.as_ref().unwrap();
    let table = data.len() - CLASS_ATTRIBUTE_BYTES - (6 + code_payload_len(code.bytecode.len(), code.exceptions.len())) - 2;
    assert_eq!(data[table..table + 2], [0, 1]);
    let class = parse(&data[..table + 2]).unwrap();
    assert!(class.warnings.iter().any(|w| w == "method attribute table ended early"), "{:?}", class.warnings);
    assert!(!class.warnings.iter().any(|w| w.contains("Code attribute table")), "{:?}", class.warnings);
    assert_eq!(class.methods.len(), 4);
    assert_eq!(class.methods[..3], full.methods[..3]);
    assert!(class.methods[3].code.is_none());
}

/// A complete Code payload whose nested attribute table claims an attribute it does not hold.
#[test]
fn truncated_nested_code_attribute_table_reports_a_code_warning() {
    let mut data = hello_class();
    let full = parse(&data).unwrap();
    let nested_count = data.len() - CLASS_ATTRIBUTE_BYTES - 2;
    assert_eq!(data[nested_count..nested_count + 2], [0, 0]);
    data[nested_count + 1] = 1;
    let class = parse(&data).unwrap();
    assert_eq!(class.warnings, ["Code attribute table ended early"]);
    // The outer payload was complete, so the method, its Code and the class attributes remain.
    assert_eq!(class.methods, full.methods);
    assert_eq!(class.source_file.as_deref(), Some("Hello.java"));
}

/// The complete class still reports no truncation warning.
#[test]
fn complete_member_attribute_tables_are_accepted() {
    let data = hello_class();
    let class = parse(&data).unwrap();
    assert!(class.warnings.is_empty());
}
