use craft_ui::dialog::{FieldRefusal, StackDialog};
use serde_json::Value;

struct Sheets(usize, i64, u64);

impl StackDialog for Sheets {
    fn set_json_field(&mut self, _: &Context, field: &str, value: Value) -> Result<(), String> {
        let rejects = || FieldRefusal::Rejects(&value).message(field);
        let index = value.as_u64().and_then(|index| usize::try_from(index).ok());
        let offset = value.get("offset").and_then(|offset| offset.as_i64());
        let count = value.get("count").and_then(Value::as_u64);
        *self = Sheets(index.ok_or_else(rejects)?, offset.ok_or_else(rejects)?, count.ok_or_else(rejects)?);
        Ok(())
    }
}
