//! References carry a workbook uid; each workbook has its own sheet/cell context.
use super::{
    Args, Excel, Host, Json, R, Value, VbaError, XlObj, json,
    operations::{bind, put},
};
use crate::host::HostError;
use crate::vba::value::Obj;
use std::rc::Rc;
struct ScopedHost<'a> {
    host: &'a mut dyn Host,
    uid: u64,
}
impl Host for ScopedHost<'_> {
    fn call(&mut self, method: &str, mut params: Json) -> Result<Json, HostError> {
        if method == "host/sync" {
            let Some(o) = params.as_object_mut() else { return Err(HostError { code: 1, message: "invalid scoped host request".into(), data: Json::Null }) };
            o.insert("book".into(), json!(self.uid.to_string()));
        }
        self.host.call(method, params)
    }
}
fn uid(p: &Json) -> R<u64> {
    p.as_str().and_then(|n| n.parse().ok()).filter(|n| *n > 0).ok_or_else(|| VbaError::new(1004))
}
impl Excel {
    pub(super) fn book_request(&mut self, host: &mut dyn Host, p: Json) -> R<Json> {
        self.flush(host)?;
        let out = host.call("host/workbooks", p).map_err(super::host_error)?;
        if !self.bound
            && let Some(owner) = out.get("owner")
        {
            self.owner_uid = Some(uid(owner)?);
        }
        if let Some(enabled) = out.get("eventsEnabled").and_then(Json::as_bool) {
            self.events_disabled = !enabled;
        }
        if self.track_events
            && !self.events_disabled
            && let Some(events) = out.get("events").and_then(Json::as_array)
        {
            if self.events.len().saturating_add(events.len()) > 1024 {
                return Err(VbaError::with(7, "Too many pending document events"));
            }
            self.events.extend(events.iter().cloned());
        }
        Ok(out)
    }
    fn owner(&mut self, host: &mut dyn Host) -> R<u64> {
        if let Some(id) = self.owner_uid {
            Ok(id)
        } else {
            self.book_request(host, json!({"op":"list"}))?;
            self.owner_uid.ok_or(VbaError::new(1004))
        }
    }
    pub(super) fn in_book(&self, id: u64, o: XlObj) -> XlObj {
        if matches!(o, XlObj::Application | XlObj::Workbooks) || Some(id) == self.owner_uid { o } else { XlObj::InWorkbook(id, Rc::new(o)) }
    }
    fn wrap_book(&self, id: u64, v: Value) -> Value {
        if let Value::Object(Obj::Xl(o)) = v { Value::Object(Obj::Xl(self.in_book(id, o))) } else { v }
    }
    fn unscoped(&mut self, host: &mut dyn Host, id: u64, v: &Value) -> R<Value> {
        if let Value::Object(Obj::Xl(o)) = v {
            return match o {
                XlObj::InWorkbook(book, inner) if *book == id => Ok(Value::Object(Obj::Xl((**inner).clone()))),
                XlObj::InWorkbook(..) => Err(VbaError::with(1004, "This operation requires arguments in the same workbook")),
                XlObj::Application | XlObj::Workbooks => Ok(v.clone()),
                _ if self.owner(host)? == id => Ok(v.clone()),
                _ => Err(VbaError::with(1004, "This operation requires arguments in the same workbook")),
            };
        }
        Ok(v.clone())
    }
    pub(super) fn scoped_member(&mut self, host: &mut dyn Host, id: u64, o: &XlObj, name: &str, args: Args, named: &[(String, Value)]) -> R<Value> {
        self.owner(host)?;
        self.flush(host)?;
        let a = args.iter().map(|v| self.unscoped(host, id, v)).collect::<R<Vec<_>>>()?;
        let n = named.iter().map(|(k, v)| Ok((k.clone(), self.unscoped(host, id, v)?))).collect::<R<Vec<_>>>()?;
        if !self.books.contains_key(&id) && self.books.len() >= 64 {
            return Err(VbaError::new(7));
        }
        let mut book = self.books.remove(&id).unwrap_or_default();
        book.owner_uid = Some(id);
        book.bound = true;
        book.events_disabled = self.events_disabled;
        book.track_events = self.track_events;
        book.forget();
        let mut h = ScopedHost { host, uid: id };
        let result = book.member(&mut h, o, name, &a, &n).and_then(|v| {
            book.flush(&mut h)?;
            Ok(v)
        });
        self.events_disabled = book.events_disabled;
        if self.events.len().saturating_add(book.events.len()) > 1024 {
            return Err(VbaError::new(7));
        }
        self.events.extend(book.events.drain(..));
        self.books.insert(id, book);
        self.forget();
        result.map(|v| self.wrap_book(id, v))
    }
    pub(super) fn scoped_assign(&mut self, host: &mut dyn Host, id: u64, o: &XlObj, name: &str, args: Args, value: &Value) -> R<()> {
        self.owner(host)?;
        self.flush(host)?;
        let a = args.iter().map(|v| self.unscoped(host, id, v)).collect::<R<Vec<_>>>()?;
        let value = self.unscoped(host, id, value)?;
        if !self.books.contains_key(&id) && self.books.len() >= 64 {
            return Err(VbaError::new(7));
        }
        let mut book = self.books.remove(&id).unwrap_or_default();
        book.owner_uid = Some(id);
        book.bound = true;
        book.events_disabled = self.events_disabled;
        book.track_events = self.track_events;
        book.forget();
        let mut h = ScopedHost { host, uid: id };
        let result = book.assign(&mut h, o, name, &a, &value).and_then(|_| book.flush(&mut h));
        self.events_disabled = book.events_disabled;
        if self.events.len().saturating_add(book.events.len()) > 1024 {
            return Err(VbaError::new(7));
        }
        self.events.extend(book.events.drain(..));
        self.books.insert(id, book);
        self.forget();
        result
    }
    pub(super) fn scoped_items(&mut self, host: &mut dyn Host, id: u64, o: &XlObj) -> R<Vec<Value>> {
        self.owner(host)?;
        self.flush(host)?;
        if !self.books.contains_key(&id) && self.books.len() >= 64 {
            return Err(VbaError::new(7));
        }
        let mut book = self.books.remove(&id).unwrap_or_default();
        book.owner_uid = Some(id);
        book.bound = true;
        book.events_disabled = self.events_disabled;
        book.track_events = self.track_events;
        book.forget();
        let values = book.items(&mut ScopedHost { host, uid: id }, o);
        self.events_disabled = book.events_disabled;
        if self.events.len().saturating_add(book.events.len()) > 1024 {
            return Err(VbaError::new(7));
        }
        self.events.extend(book.events.drain(..));
        self.books.insert(id, book);
        values.map(|v| v.into_iter().map(|v| self.wrap_book(id, v)).collect())
    }
    pub(super) fn scoped_value(&mut self, host: &mut dyn Host, id: u64, o: &XlObj) -> R<Value> {
        if matches!(o, XlObj::Range(_) | XlObj::MultiRange(_)) { self.scoped_member(host, id, o, "value", &[], &[]) } else { Err(VbaError::new(438)) }
    }
    pub(super) fn active_book(&mut self, host: &mut dyn Host) -> R<u64> {
        let info = self.book_request(host, json!({"op":"list"}))?;
        uid(info.get("active").ok_or(VbaError::new(1004))?)
    }
    pub(super) fn activate_book(&mut self, host: &mut dyn Host) -> R<Value> {
        let id = self.owner(host)?;
        self.book_request(host, json!({"op":"activate","uid":id.to_string()}))?;
        self.forget();
        Ok(Value::Empty)
    }
    pub(super) fn workbooks(&mut self, host: &mut dyn Host, p: &str, args: Args, named: &[(String, Value)]) -> R<Value> {
        let object = |o| Value::Object(Obj::Xl(o));
        if p == "application" || p == "parent" {
            bind(args, named, &[], 0)?;
            return Ok(object(XlObj::Application));
        }
        if p == "add" {
            let a = bind(args, named, &["Template"], 0)?;
            if let Some(v) = a.first().filter(|v| !matches!(v, Value::Missing))
                && v.to_i32()? != -4167
            {
                return Err(VbaError::with(1004, "Add supports a blank worksheet workbook"));
            }
            self.owner(host)?;
            let out = self.book_request(host, json!({"op":"add"}))?;
            let id = uid(out.get("uid").ok_or(VbaError::new(1004))?)?;
            return Ok(object(self.in_book(id, XlObj::Workbook)));
        }
        if p == "open" {
            let a = bind(
                args,
                named,
                &[
                    "Filename",
                    "UpdateLinks",
                    "ReadOnly",
                    "Format",
                    "Password",
                    "WriteResPassword",
                    "IgnoreReadOnlyRecommended",
                    "Origin",
                    "Delimiter",
                    "Editable",
                    "Notify",
                    "Converter",
                    "AddToMru",
                    "Local",
                    "CorruptLoad",
                ],
                1,
            )?;
            let mut params = json!({"op":"open","path":a.first().ok_or(VbaError::new(449))?.to_str()?});
            for (i, key) in [(2, "readOnly"), (4, "password")] {
                if let Some(v) = a.get(i).filter(|v| !matches!(v, Value::Missing)) {
                    put(&mut params, key, if i == 2 { json!(v.to_bool()?) } else { json!(v.to_str()?) })?;
                }
            }
            for (i, v) in a.iter().enumerate().skip(1).filter(|(_, v)| !matches!(v, Value::Missing)) {
                if matches!(i, 2 | 4) {
                    continue;
                }
                let allowed = match i {
                    1 | 14 => v.to_i32()? == 0,
                    6 | 9 | 10 | 12 | 13 => !v.to_bool()?,
                    5 => v.to_str()?.is_empty(),
                    _ => false,
                };
                if !allowed {
                    return Err(VbaError::with(1004, "This Workbooks.Open option is not supported"));
                }
            }
            self.owner(host)?;
            let out = self.book_request(host, params)?;
            let id = uid(out.get("uid").ok_or(VbaError::new(1004))?)?;
            return Ok(object(self.in_book(id, XlObj::Workbook)));
        }
        let a = bind(args, named, if p == "item" { &["Index"] } else { &[] }, usize::from(p == "item"))?;
        let info = self.book_request(host, json!({"op":"list"}))?;
        let books = info.get("books").and_then(Json::as_array).filter(|b| b.len() <= 64).ok_or(VbaError::new(1004))?;
        match p {
            "count" => Ok(Value::Long(books.len() as i32)),
            "item" => {
                let index = a.first().ok_or(VbaError::new(449))?;
                let found = match index {
                    Value::Str(name) => books.iter().find(|b| b.get("name").and_then(Json::as_str).is_some_and(|n| n.eq_ignore_ascii_case(name))),
                    v => v.to_i64()?.checked_sub(1).and_then(|n| usize::try_from(n).ok()).and_then(|i| books.get(i)),
                }
                .ok_or(VbaError::new(9))?;
                Ok(object(self.in_book(uid(found.get("uid").ok_or(VbaError::new(1004))?)?, XlObj::Workbook)))
            }
            _ => Err(VbaError::new(438)),
        }
    }
    pub(super) fn workbook_items(&mut self, host: &mut dyn Host) -> R<Vec<Value>> {
        let info = self.book_request(host, json!({"op":"list"}))?;
        let books = info.get("books").and_then(Json::as_array).filter(|b| b.len() <= 64).ok_or(VbaError::new(1004))?;
        books.iter().map(|b| Ok(Value::Object(Obj::Xl(self.in_book(uid(b.get("uid").ok_or(VbaError::new(1004))?)?, XlObj::Workbook))))).collect()
    }
}

impl Excel {
    fn range_descriptor(&mut self, host: &mut dyn Host, o: &XlObj) -> R<(u64, Json)> {
        match o {
            XlObj::Range(r) => {
                let id = self.owner(host)?;
                Ok((id, json!({"book":id.to_string(),"path":self.range_path(r)})))
            }
            XlObj::InWorkbook(id, inner) => {
                let XlObj::Range(r) = inner.as_ref() else {
                    return Err(VbaError::new(1004));
                };
                let book = self.books.get(id).ok_or(VbaError::new(1004))?;
                Ok((*id, json!({"book":id.to_string(),"path":book.range_path(r)})))
            }
            _ => Err(VbaError::new(1004)),
        }
    }
    pub(super) fn cross_copy(&mut self, host: &mut dyn Host, o: &XlObj, method: &str, args: Args, named: &[(String, Value)]) -> R<Option<Value>> {
        let a = bind(args, named, &["Destination"], 0)?;
        let Some(v) = a.first().filter(|v| !matches!(v, Value::Missing)) else {
            return Ok(None);
        };
        let Value::Object(Obj::Xl(dest)) = v else {
            return Err(VbaError::new(13));
        };
        let (source, src) = self.range_descriptor(host, o)?;
        let (target, dst) = self.range_descriptor(host, dest)?;
        if source == target {
            return Ok(None);
        }
        self.book_request(host, json!({"op":"copy","cut":method=="cut","source":src,"destination":dst}))?;
        self.forget();
        for book in self.books.values_mut() {
            book.forget();
        }
        Ok(Some(Value::Empty))
    }
}
impl Excel {
    pub(super) fn transfer_sheet(&mut self, host: &mut dyn Host, o: &XlObj, method: &str, args: Args, named: &[(String, Value)]) -> R<Option<Value>> {
        let (source, sheet) = match o {
            XlObj::Worksheet(i) => (self.owner(host)?, *i),
            XlObj::InWorkbook(id, o) => match o.as_ref() {
                XlObj::Worksheet(i) => (*id, *i),
                _ => return Ok(None),
            },
            _ => return Ok(None),
        };
        let a = bind(args, named, &["Before", "After"], 0)?;
        let supplied = a.iter().enumerate().filter(|(_, v)| !matches!(v, Value::Missing)).collect::<Vec<_>>();
        if supplied.len() > 1 {
            return Err(VbaError::new(1004));
        }
        let path = if Some(source) == self.owner_uid { self.sheet_path(sheet) } else { self.books.get(&source).ok_or(VbaError::new(1004))?.sheet_path(sheet) };
        let mut p = json!({"op":"sheet","method":method,"source":{"book":source.to_string(),"path":path}});
        if let Some((at, v)) = supplied.first() {
            let (id, i) = match v {
                Value::Object(Obj::Xl(XlObj::Worksheet(i))) => (self.owner(host)?, *i),
                Value::Object(Obj::Xl(XlObj::InWorkbook(id, o))) => match o.as_ref() {
                    XlObj::Worksheet(i) => (*id, *i),
                    _ => return Err(VbaError::new(13)),
                },
                _ => return Err(VbaError::new(13)),
            };
            if id == source {
                return Ok(None);
            }
            let path = if Some(id) == self.owner_uid { self.sheet_path(i) } else { self.books.get(&id).ok_or(VbaError::new(1004))?.sheet_path(i) };
            put(&mut p, "destination", json!({"book":id.to_string(),"path":path}))?;
            put(&mut p, "after", json!(*at == 1))?;
        }
        if method == "move" && self.relocations.len() >= 64 {
            return Err(VbaError::new(7));
        }
        let out = self.book_request(host, p)?;
        if method == "move" {
            let dest = uid(out.get("uid").ok_or(VbaError::new(1004))?)?;
            let name = out.get("name").and_then(Json::as_str).ok_or(VbaError::new(1004))?;
            let index = if Some(dest) == self.owner_uid { self.sheet_id(name) } else { self.books.entry(dest).or_default().sheet_id(name) };
            self.relocations.insert((source, sheet), (dest, index));
            let marker = format!("\0deleted:{}", out.get("sheetUid").and_then(Json::as_u64).ok_or(VbaError::new(1004))?);
            let context = if Some(source) == self.owner_uid { Some(&mut *self) } else { self.books.get_mut(&source) };
            if let Some(c) = context
                && let Some(n) = c.sheets.get_mut(sheet)
            {
                *n = marker;
            }
        }
        self.forget();
        for b in self.books.values_mut() {
            b.forget();
        }
        Ok(Some(Value::Empty))
    }
    pub(super) fn relocated(&self, o: &XlObj) -> XlObj {
        o.relocate(self.owner_uid, None, &self.relocations)
    }
    pub(super) fn relocated_value(&self, v: &Value) -> Value {
        match v {
            Value::Object(Obj::Xl(o)) => Value::Object(Obj::Xl(self.relocated(o))),
            _ => v.clone(),
        }
    }
}
impl XlObj {
    fn sheet_index(&self) -> Option<usize> {
        match self {
            Self::Worksheet(i)
            | Self::PageSetup(i)
            | Self::ListObjects(i)
            | Self::Shapes(i)
            | Self::ChartObjects(i)
            | Self::PivotTables(i)
            | Self::AutoFilter(i)
            | Self::Filters(i)
            | Self::Filter(i, _) => Some(*i),
            Self::Feature(r, _) | Self::Range(r) | Self::Borders(r, _) | Self::Font(r) | Self::Interior(r) | Self::Rows(r) | Self::Columns(r) => Some(r.sheet),
            Self::MultiRange(r) | Self::Areas(r) | Self::MultiFont(r) | Self::MultiInterior(r) => r.first().map(|r| r.sheet),
            Self::Table(t) => Some(t.sheet),
            Self::Shape(c) => Some(c.sheet),
            Self::Chart(c) => Some(c.sheet),
            Self::FormatCondition(c) => Some(c.range.sheet),
            Self::Pivot(p) => Some(p.sheet),
            Self::Names(i) | Self::DefinedName { sheet: i, .. } => *i,
            _ => None,
        }
    }
    fn set_sheet(&mut self, i: usize) {
        match self {
            Self::Worksheet(n)
            | Self::PageSetup(n)
            | Self::ListObjects(n)
            | Self::Shapes(n)
            | Self::ChartObjects(n)
            | Self::PivotTables(n)
            | Self::AutoFilter(n)
            | Self::Filters(n)
            | Self::Filter(n, _) => *n = i,
            Self::Feature(r, _) | Self::Range(r) | Self::Borders(r, _) | Self::Font(r) | Self::Interior(r) | Self::Rows(r) | Self::Columns(r) => r.sheet = i,
            Self::MultiRange(r) | Self::Areas(r) | Self::MultiFont(r) | Self::MultiInterior(r) => {
                for r in Rc::make_mut(r) {
                    r.sheet = i
                }
            }
            Self::Table(t) => t.sheet = i,
            Self::Shape(c) => c.sheet = i,
            Self::Chart(c) => c.sheet = i,
            Self::FormatCondition(c) => c.range.sheet = i,
            Self::Pivot(p) => p.sheet = i,
            Self::Names(n) | Self::DefinedName { sheet: n, .. } => *n = Some(i),
            _ => {}
        }
    }
    pub(crate) fn relocate(&self, owner: Option<u64>, scope: Option<u64>, moves: &std::collections::BTreeMap<(u64, usize), (u64, usize)>) -> Self {
        let (book, mut inner) = match self {
            Self::InWorkbook(id, o) => (Some(*id), (**o).clone()),
            o => (scope.or(owner), o.clone()),
        };
        let Some(mut book) = book else {
            return self.clone();
        };
        let Some(mut index) = inner.sheet_index() else {
            return self.clone();
        };
        let mut changed = false;
        for _ in 0..64 {
            let Some((to, i)) = moves.get(&(book, index)).copied() else {
                break;
            };
            book = to;
            index = i;
            changed = true;
        }
        if !changed {
            return self.clone();
        }
        inner.set_sheet(index);
        if Some(book) == scope.or(owner) { inner } else { Self::InWorkbook(book, Rc::new(inner)) }
    }
}
#[cfg(test)]
mod tests {
    use super::super::XlRange;
    use super::*;
    #[test]
    fn moved_objects_keep_their_sheet_and_workbook_scope() {
        let r = XlRange { sheet: 0, r1: 0, c1: 0, r2: 1, c2: 1 };
        let mut moves = std::collections::BTreeMap::new();
        moves.insert((1, 0), (2, 1));
        for o in [
            XlObj::Worksheet(0),
            XlObj::PageSetup(0),
            XlObj::Range(r),
            XlObj::Font(r),
            XlObj::Borders(r, Some(7)),
            XlObj::Names(Some(0)),
            XlObj::AutoFilter(0),
            XlObj::Areas(Rc::new(vec![r])),
        ] {
            let moved = o.relocate(Some(1), None, &moves);
            let XlObj::InWorkbook(book, inner) = moved else { panic!("lost workbook scope") };
            assert_eq!(book, 2);
            assert_eq!(inner.sheet_index(), Some(1));
        }
        let foreign = XlObj::InWorkbook(2, Rc::new(XlObj::Range(r)));
        assert_eq!(foreign.relocate(Some(1), None, &moves), foreign);
        moves.insert((2, 1), (1, 2));
        assert_eq!(XlObj::Worksheet(0).relocate(Some(1), None, &moves), XlObj::Worksheet(2));
    }
}
