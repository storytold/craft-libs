//! Explicit recalculation invalidates cached formula values across workbook contexts.
use super::{Args, Excel, Host, R, Value, VbaError, XlObj, json, operations};
impl Excel {
    pub(super) fn forget_calculation(&mut self) {
        self.forget();
        for book in self.books.values_mut() {
            book.forget_calculation();
        }
    }
    pub(super) fn calculate(&mut self, host: &mut dyn Host, target: &XlObj, args: Args, named: &[(String, Value)]) -> R<Value> {
        operations::bind(args, named, &[], 0)?;
        let result = match target {
            XlObj::Application => self.book_request(host, json!({"op":"calculate"})),
            XlObj::Worksheet(sheet) => self.call_host(host, self.sheet_path(*sheet), "calculate", Vec::new()),
            XlObj::Range(range) | XlObj::Rows(range) | XlObj::Columns(range) => self.call_host(host, self.range_path(range), "calculate", Vec::new()),
            _ => return Err(VbaError::new(438)),
        };
        self.forget_calculation();
        result?;
        Ok(Value::Empty)
    }
}
