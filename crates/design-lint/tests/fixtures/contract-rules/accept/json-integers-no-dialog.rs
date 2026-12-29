use craft_ui::dialog::{DialogHost, StackDialog};
use serde_json::Value;

fn open_dialog(host: &mut DialogHost, dialog: impl StackDialog) {
    host.open(dialog);
}

fn result_count(result: &Value) -> Option<u64> {
    result.get("count")?.as_u64()
}

fn version(document: &Value) -> Option<u64> {
    document.get("version").and_then(Value::as_u64)
}

fn offset(document: &Value) -> Option<i64> {
    document.get("offset")?.as_i64()
}
