//! Bounded, side-effect-free stored-value trees. Cycles are path-local and never dereferenced.
use super::{BTreeSet, Interp, Json, Obj, Rc, Value, clipped, inspect, json};
fn put(out: &mut Json, key: &str, value: Json) {
    if let Some(o) = out.as_object_mut() {
        o.insert(key.into(), value);
    }
}
#[derive(Default)]
pub(super) struct Preview {
    pub depth: usize,
    remaining: usize,
    seen: BTreeSet<(u8, usize)>,
}
impl Preview {
    pub fn new(depth: usize) -> Self {
        Self { depth, remaining: 256, ..Default::default() }
    }
    pub fn value(&mut self, it: &Interp<'_>, name: &str, v: &Value, depth: usize) -> Json {
        let mut out = inspect(name, v);
        let identity = match v {
            Value::Array(a) => Some((0, Rc::as_ptr(a) as usize)),
            Value::Record(r) => Some((1, Rc::as_ptr(r) as usize)),
            Value::Object(Obj::Class(c)) => usize::try_from(c.id).ok().map(|id| (2, id)),
            Value::Object(Obj::Collection(c)) => Some((3, Rc::as_ptr(c) as usize)),
            Value::Object(Obj::Dictionary(d)) => Some((4, Rc::as_ptr(d) as usize)),
            _ => None,
        };
        put(&mut out, "expandable", json!(identity.is_some()));
        if depth == 0 || identity.is_none() {
            return out;
        }
        if self.remaining == 0 {
            put(&mut out, "childrenTruncated", json!(true));
            return out;
        }
        let Some(id) = identity else {
            return out;
        };
        if !self.seen.insert(id) {
            put(&mut out, "cycle", json!(true));
            return out;
        }
        let mut values: Vec<(String, Result<Value, String>)> = Vec::new();
        let mut total = 0usize;
        let mut error = None;
        let limit = self.remaining.min(32);
        match v {
            Value::Record(r) => {
                total = r.fields.len();
                let mut names: Vec<_> = r.fields.keys().take(128).collect();
                names.sort();
                for n in names.into_iter().take(limit) {
                    if let Some(s) = r.fields.get(n) {
                        values.push((n.clone(), super::super::debug_eval::stored(s)));
                    }
                }
            }
            Value::Object(Obj::Class(c)) => {
                if let Some(i) = it.instances.get(&c.id) {
                    total = i.vars.len();
                    let mut names: Vec<_> = i.vars.keys().take(128).collect();
                    names.sort();
                    for n in names.into_iter().take(limit) {
                        if let Some(s) = i.vars.get(n) {
                            values.push((n.clone(), super::super::debug_eval::stored(s)));
                        }
                    }
                }
            }
            Value::Array(a) => match a.try_borrow() {
                Ok(a) => {
                    total = a.data.len();
                    for (at, v) in a.data.iter().enumerate().take(limit) {
                        let mut rest = at;
                        let mut indexes = Vec::new();
                        let mut valid = true;
                        for (lo, hi) in a.bounds.iter().rev().take(16) {
                            let len = hi.checked_sub(*lo).and_then(|n| n.checked_add(1)).and_then(|n| usize::try_from(n).ok()).filter(|n| *n > 0);
                            if let Some(len) = len {
                                let offset = rest % len;
                                rest /= len;
                                if let Some(index) = i64::try_from(offset).ok().and_then(|o| lo.checked_add(o)) {
                                    indexes.push(index.to_string());
                                } else {
                                    valid = false;
                                }
                            } else {
                                valid = false;
                            }
                        }
                        indexes.reverse();
                        let label = if valid && a.bounds.len() <= 16 { format!("({})", indexes.join(",")) } else { format!("#{at}") };
                        values.push((label, Ok(v.clone())));
                    }
                }
                Err(_) => error = Some("Array currently borrowed"),
            },
            Value::Object(Obj::Collection(c)) => match c.try_borrow() {
                Ok(c) => {
                    total = c.len();
                    for (i, (key, v)) in c.iter().enumerate().take(limit) {
                        values.push((key.as_ref().map(|s| clipped(s)).unwrap_or_else(|| format!("({})", i + 1)), Ok(v.clone())));
                    }
                }
                Err(_) => error = Some("Collection currently borrowed"),
            },
            Value::Object(Obj::Dictionary(d)) => match d.try_borrow() {
                Ok(d) => {
                    total = d.entries.len();
                    for (i, (_, v)) in d.entries.iter().enumerate().take(limit) {
                        values.push((format!("Item #{}", i + 1), Ok(v.clone())));
                    }
                }
                Err(_) => error = Some("Dictionary currently borrowed"),
            },
            _ => {}
        }
        let mut children = Vec::new();
        for (name, value) in values {
            if self.remaining == 0 {
                break;
            }
            self.remaining -= 1;
            children.push(match value {
                Ok(v) => self.value(it, &name, &v, depth - 1),
                Err(e) => json!({"name":clipped(&name),"value":e,"type":"unavailable"}),
            });
        }
        if let Some(e) = error {
            put(&mut out, "childrenError", json!(e));
        }
        put(&mut out, "childrenTruncated", json!(total > children.len()));
        put(&mut out, "children", json!(children));
        self.seen.remove(&id);
        out
    }
}
pub(super) fn depth(p: &Json) -> Result<usize, String> {
    match p.get("previewDepth") {
        None => Ok(0),
        Some(v) => v.as_u64().filter(|n| *n <= 4).and_then(|n| usize::try_from(n).ok()).ok_or_else(|| "Inspection depth must be 0..4".into()),
    }
}
