use craft_ui::dialog::{FieldRefusal, StackDialog, read_json, whole_number};
use serde_json::Value;

struct Sheets(usize, Vec<u32>, f64);

impl StackDialog for Sheets {
    fn set_json_field(&mut self, _: &Context, field: &str, value: Value) -> Result<(), String> {
        let rejects = || FieldRefusal::Rejects(&value).message(field);
        self.0 = value.get("index").and_then(whole_number).ok_or_else(rejects)?;
        self.1 = read_json(&value).map_err(|_| rejects())?;
        self.2 = value.as_f64().ok_or_else(rejects)?;
        Ok(())
    }
}
