//! `contract/json-integers`: use `whole_number` or `read_json` for whole numbers from automation.
//!
//! `Value::as_u64` and `Value::as_i64` give `None` for `4.0`. The rule checks files that name `FieldRefusal`,
//! which `set_json_field` uses to report rejected inputs. It skips test files.

use crate::report::Finding;

use super::Cx;
use super::sites::Kind;

pub const ID: &str = "contract/json-integers";

/// The type that identifies files that report rejected field values.
const FIELD_REFUSAL: &str = "FieldRefusal";

/// The readers that refuse a zero fraction.
const READERS: [&str; 2] = ["as_u64", "as_i64"];

pub(super) fn check(cx: &Cx<'_>, out: &mut Vec<Finding>) {
    let names_field_refusal = |kind: &Kind| matches!(kind, Kind::Path { path, .. } if path.iter().any(|s| s == FIELD_REFUSAL));
    if crate::is_test_path(cx.path) || !cx.sites.iter().any(|site| names_field_refusal(&site.kind)) {
        return;
    }
    for site in &cx.sites {
        let reader = match &site.kind {
            Kind::Method { name, args, .. } if args.count == 0 => name,
            Kind::Path { path, in_use: false, .. } if path.len() > 1 => &path[path.len() - 1],
            _ => continue,
        };
        if READERS.contains(&reader.as_str()) {
            cx.flag(
                out,
                ID,
                ID,
                site,
                format!("`{reader}` refuses a whole number written `4.0`; use `craft_ui::dialog::whole_number`, or `read_json` for a whole value"),
            );
        }
    }
}
