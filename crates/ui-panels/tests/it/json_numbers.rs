//! The numbers automation sends to a dialog's fields.

use craft_ui::dialog::{read_json, set_serde_field, whole_number};
use craft_ui::testing::trial;
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Options {
    quality: u8,
    scale: f64,
    size: Size,
    extra: serde_json::Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Size {
    columns: Option<u32>,
    rows: Vec<i32>,
}

fn options() -> Options {
    Options { quality: 60, scale: 1.0, size: Size { columns: None, rows: vec![1] }, extra: json!(2.0) }
}

#[trial]
fn a_whole_number_can_have_a_zero_fraction() {
    assert_eq!(whole_number(&json!(4)), Some(4_u8));
    assert_eq!(whole_number(&json!(4.0)), Some(4_usize));
    assert_eq!(whole_number(&json!(-4.0)), Some(-4_i64));
    assert_eq!(whole_number(&json!(u64::MAX)), Some(u64::MAX), "an integer keeps its full range");
    assert_eq!(whole_number(&json!(9_007_199_254_740_991.0)), Some(9_007_199_254_740_991_i64));
    for refused in [json!(4.5), json!(-1), json!(256.0), json!(9_007_199_254_740_992.0), json!(1e300), json!("4"), json!(null)] {
        assert_eq!(whole_number::<u8>(&refused), None, "{refused} is no u8");
    }
    assert_eq!(whole_number::<i64>(&json!(9_007_199_254_740_992.0)), None, "a float this large can stand for two integers");
}

#[trial]
fn a_serde_field_takes_whole_numbers_with_a_zero_fraction() {
    let mut value = options();
    assert_eq!(set_serde_field(&mut value, "quality", json!(80.0)), Ok(()));
    assert_eq!(set_serde_field(&mut value, "size.columns", json!(3.0)), Ok(()));
    assert_eq!(set_serde_field(&mut value, "size", json!({"columns": 5.0, "rows": [2.0, -3]})), Ok(()));
    let expected = Options { quality: 80, size: Size { columns: Some(5), rows: vec![2, -3] }, ..options() };
    assert_eq!(value, expected, "the fields that were not set keep their values");

    for (field, refused) in [("quality", json!(80.5)), ("quality", json!(256.0)), ("size", json!({"columns": 5.0, "rows": [0.5]}))] {
        let message = set_serde_field(&mut value, field, refused.clone()).expect_err("the field refuses it");
        assert_eq!(message, format!("`{field}` can't take {refused}"), "the message names the value as it was sent");
    }
    assert_eq!(value, expected, "a refused value changes nothing");
}

#[trial]
fn a_value_read_whole_keeps_its_numbers_unless_an_integer_needs_them() {
    let sent = |quality: serde_json::Value| json!({"quality": quality, "scale": 2, "size": {"columns": null, "rows": []}, "extra": 2.0});
    let read = |quality| read_json::<Options>(&sent(quality));
    let as_written = read(json!(7)).expect("a u8");
    assert_eq!((as_written.quality, as_written.scale, as_written.extra), (7, 2.0, json!(2.0)));
    assert_eq!(read(json!(7.0)).expect("a u8 with a zero fraction").quality, 7);
    assert!(read(json!(7.5)).is_err());
}
