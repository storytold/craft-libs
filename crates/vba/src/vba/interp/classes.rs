//! User class instances. Arena handles avoid Rust reference cycles and cross-host pointers.
#[cfg(test)]
use super::{Program, json};

use super::{
    ArgVal, Array, BTreeSet, HashMap, Interp, Obj, ProcKind, R, Rc, RefCell, Slot, Ty, Value, VbaError, X, array_slot, compile_err, default_of, slot,
    slot_value, state_type_name, ty_of,
};
use crate::vba::value::ClassRef;

pub(super) const MAX_INSTANCES: usize = 1024;
const MAX_FIELDS: usize = 50_000;
pub(super) struct Instance {
    pub module: usize,
    pub vars: HashMap<String, Slot>,
    pub terminated: bool,
}
impl Interp<'_> {
    /// Only actual project class modules are constructible; form/document defaults use the host.
    pub fn register_classes(&mut self, names: &[String]) {
        self.classes = names
            .iter()
            .filter_map(|name| self.module_index(name))
            .filter(|mi| self.prog.modules.get(*mi).is_some_and(|m| !self.forms.iter().any(|(name, _)| name.eq_ignore_ascii_case(&m.name))))
            .collect();
    }
    pub(super) fn new_object(&mut self, name: &str) -> X<Value> {
        if !self.module_index(name).is_some_and(|mi| self.classes.contains(&mi))
            && let Some(kind) = crate::ado::kind(name)
        {
            let flushed = self.model.flush(self.host);
            self.x(flushed)?;
            let result = crate::ado::create(self.host, kind, name);
            return self.x(result);
        }
        if name.eq_ignore_ascii_case("Scripting.Dictionary") || name.eq_ignore_ascii_case("Dictionary") {
            return Ok(Value::Object(Obj::Dictionary(Rc::new(RefCell::new(super::super::dictionary::Dictionary::default())))));
        }
        if name.eq_ignore_ascii_case("Collection") {
            return Ok(Value::Object(Obj::Collection(Rc::new(RefCell::new(Vec::new())))));
        }
        if let Some((_, _, error)) = self.prog.broken.iter().find(|(n, _, _)| n.eq_ignore_ascii_case(name)) {
            return Err(self.fail(compile_err(error.clone())));
        }
        if self.module_index(name).is_none() && name.contains('.') {
            let flushed = self.model.flush(self.host);
            self.x(flushed)?;
            let result = crate::com::create(self.host, name);
            return self.x(result);
        }
        let module = self
            .module_index(name)
            .filter(|m| self.classes.contains(m))
            .ok_or_else(|| self.fail(VbaError::with(429, format!("Can't create {name}: no constructible class module"))))?;
        if self.instances.len() >= MAX_INSTANCES {
            return Err(self.fail(VbaError::with(7, "Too many VBA class instances")));
        }
        let m = self.prog.modules.get(module).ok_or_else(|| self.fail(VbaError::new(429)))?;
        let count = self.instances.values().map(|i| i.vars.len()).sum::<usize>().saturating_add(m.vars.len());
        if count > MAX_FIELDS {
            return Err(self.fail(VbaError::with(7, "Too many VBA instance fields")));
        }
        let scan = self.scan_references()?;
        let mut allocated = m.vars.len();
        let mut vars = HashMap::new();
        for (d, _) in &m.vars {
            if let Some(s) = self.special_declaration(module, d)? {
                vars.insert(d.name.to_ascii_lowercase(), s);
                continue;
            }
            let ty = ty_of(d.ty.as_deref());
            let value = if let Some(dims) = &d.dims {
                if dims.is_empty() {
                    Value::Empty
                } else {
                    let bounds = self.const_bounds(module, dims)?;
                    let mut count = 1usize;
                    for (lo, hi) in &bounds {
                        count = hi
                            .checked_sub(*lo)
                            .and_then(|n| n.checked_add(1))
                            .and_then(|n| usize::try_from(n).ok())
                            .and_then(|n| count.checked_mul(n))
                            .filter(|n| *n <= MAX_FIELDS)
                            .ok_or_else(|| self.fail(VbaError::new(7)))?;
                    }
                    allocated = allocated.saturating_add(count);
                    if scan.count.saturating_add(allocated) > 100_000 {
                        return Err(self.fail(VbaError::new(7)));
                    }
                    self.new_array(bounds, ty)?
                }
            } else {
                default_of(ty)
            };
            let s = if d.dims.is_some() { array_slot(value, ty) } else { slot(value, ty) };
            s.borrow_mut().dynamic_array = d.dims.as_ref().is_some_and(Vec::is_empty);
            s.borrow_mut().declared = d.ty.clone();
            s.borrow_mut().event_order = d.with_events.then_some(0);
            if d.new_object {
                s.borrow_mut().auto_new = d.ty.clone();
            }
            vars.insert(d.name.to_ascii_lowercase(), s);
        }
        let id = self.next_instance;
        self.next_instance = id.checked_add(1).ok_or_else(|| self.fail(VbaError::new(7)))?;
        self.instances.insert(id, Instance { module, vars, terminated: false });
        if let Some(pi) = m.procs.iter().position(|p| p.name.eq_ignore_ascii_case("Class_Initialize"))
            && let Err(error) = self.call_proc_in(module, pi, Vec::new(), Vec::new(), Some(id))
        {
            self.instances.remove(&id);
            return Err(error);
        }
        self.class_value(id)
    }
    pub(super) fn class_default(&self, c: &ClassRef) -> X<String> {
        if let Some(i) = &c.interface {
            return self
                .module_index(i)
                .and_then(|mi| self.prog.modules.get(mi))
                .and_then(|m| m.default_member.clone())
                .ok_or_else(|| self.fail(VbaError::new(438)));
        }
        self.instances
            .get(&c.id)
            .and_then(|i| self.prog.modules.get(i.module))
            .and_then(|m| m.default_member.clone())
            .ok_or_else(|| self.fail(VbaError::with(438, "Class has no default member")))
    }
    pub(super) fn class_value(&self, id: u64) -> X<Value> {
        let name =
            self.instances.get(&id).and_then(|i| self.prog.modules.get(i.module)).map(|m| m.name.as_str()).ok_or_else(|| self.fail(VbaError::new(91)))?;
        Ok(Value::Object(Obj::Class(ClassRef { id, name: name.into(), interface: None })))
    }
    pub(super) fn read_slot(&mut self, s: &Slot) -> X<Value> {
        let current = slot_value(s);
        s.borrow_mut().value = current;
        let auto = {
            let cell = s.borrow();
            if matches!(cell.value, Value::Nothing) { cell.auto_new.clone() } else { None }
        };
        if let Some(name) = auto {
            let value = self.new_object(&name)?;
            s.borrow_mut().value = value;
        }
        let cell = s.borrow();
        let annotate = |a: &Rc<RefCell<Array>>| {
            if a.borrow().element.is_none() {
                a.borrow_mut().element = Some(if cell.ty == Ty::Long && ty_of(cell.declared.as_deref()) == Ty::Object {
                    "Long".into()
                } else {
                    cell.declared.clone().unwrap_or_else(|| state_type_name(cell.ty).into())
                });
            }
        };
        if cell.array
            && let Value::Array(a) = &cell.value
        {
            annotate(a);
        }
        Ok(if cell.array && matches!(cell.value, Value::Empty) {
            {
                let a = Rc::new(RefCell::new(Array::default()));
                annotate(&a);
                Value::Array(a)
            }
        } else {
            cell.value.clone()
        })
    }
    pub(super) fn validate_class_type(&self, declared: Option<&str>, value: &Value) -> X<()> {
        self.cast_class(declared, value.clone()).map(|_| ())
    }
    pub(super) fn class_member(&mut self, c: &ClassRef, name: &str, pos: Vec<ArgVal>, named: Vec<(String, ArgVal)>) -> X<Value> {
        if let Some(i) = &c.interface {
            return self.interface_member(c.id, i, name, pos, named);
        }
        let module = self.instances.get(&c.id).map(|i| i.module).ok_or_else(|| self.fail(VbaError::new(91)))?;
        let m = self.prog.modules.get(module).ok_or_else(|| self.fail(VbaError::new(438)))?;
        let internal = self.frames.last().is_some_and(|f| f.module == module && f.instance.is_some());
        if let Some(pi) = m.procs.iter().position(|p| {
            p.name.eq_ignore_ascii_case(name) && matches!(p.kind, ProcKind::Sub | ProcKind::Function | ProcKind::PropertyGet) && (p.public || internal)
        }) {
            return self.call_proc_in(module, pi, pos, named, Some(c.id));
        }
        if m.vars.iter().any(|(d, public)| d.name.eq_ignore_ascii_case(name) && (*public || internal)) {
            let s = self.instances.get(&c.id).and_then(|i| i.vars.get(&name.to_ascii_lowercase())).cloned().ok_or_else(|| self.fail(VbaError::new(438)))?;
            let value = self.read_slot(&s)?;
            if pos.is_empty() && named.is_empty() {
                return Ok(value);
            }
            if let Value::Array(array) = value {
                let args = pos.iter().map(ArgVal::value).collect::<Vec<_>>();
                return self.index_array(&array, &args);
            }
            return Err(self.fail(VbaError::new(450)));
        }
        Err(self.fail(VbaError::with(438, format!("{}.{} isn't an accessible member", m.name, name))))
    }
    pub(super) fn class_assign(&mut self, c: &ClassRef, name: &str, args: Vec<Value>, value: Value, set: bool) -> X<()> {
        if let Some(i) = &c.interface {
            return self.interface_assign(c.id, i, name, args, value, set);
        }
        let module = self.instances.get(&c.id).map(|i| i.module).ok_or_else(|| self.fail(VbaError::new(91)))?;
        let m = self.prog.modules.get(module).ok_or_else(|| self.fail(VbaError::new(438)))?;
        let internal = self.frames.last().is_some_and(|f| f.module == module && f.instance.is_some());
        let kind = if set { ProcKind::PropertySet } else { ProcKind::PropertyLet };
        if let Some(pi) = m.procs.iter().position(|p| p.name.eq_ignore_ascii_case(name) && p.kind == kind && (p.public || internal)) {
            let setter = m.procs.get(pi).ok_or_else(|| self.fail(VbaError::new(450)))?;
            if args.len() >= setter.params.len() {
                return Err(self.fail(VbaError::new(450)));
            }
            let parameter = setter.params.last().ok_or_else(|| self.fail(VbaError::new(450)))?.name.clone();
            let pos = args.into_iter().map(ArgVal::Val).collect();
            self.call_proc_in(module, pi, pos, vec![(parameter, ArgVal::Val(value))], Some(c.id))?;
            return Ok(());
        }
        if m.vars.iter().any(|(d, public)| d.name.eq_ignore_ascii_case(name) && (*public || internal)) {
            let s = self.instances.get(&c.id).and_then(|i| i.vars.get(&name.to_ascii_lowercase())).cloned().ok_or_else(|| self.fail(VbaError::new(438)))?;
            if args.is_empty() {
                return self.store(&s, value, set);
            }
            return self.record_array_store(&s, &args, value, set);
        }
        Err(self.fail(VbaError::new(438)))
    }
    /// References are counted from slots/containers and current receivers. A cycle remains live,
    /// matching VBA's reference-counted lifetime; it is cleared without events by End/Reset.
    pub(super) fn collect_classes(&mut self) -> X<()> {
        if self.instances.is_empty() || self.eval_depth != 0 || self.collecting_classes {
            return Ok(());
        }
        self.collecting_classes = true;
        let result = (|| {
            for _ in 0..=MAX_INSTANCES {
                let referenced = self.class_references()?;
                let Some(id) = self.instances.keys().find(|id| !referenced.contains(id)).copied() else {
                    return Ok(());
                };
                let (module, terminate) = self.instances.get(&id).map(|i| (i.module, !i.terminated)).ok_or_else(|| self.fail(VbaError::new(91)))?;
                if let Some(instance) = self.instances.get_mut(&id) {
                    instance.terminated = true;
                }
                if terminate
                    && let Some(pi) = self.prog.modules.get(module).and_then(|m| m.procs.iter().position(|p| p.name.eq_ignore_ascii_case("Class_Terminate")))
                {
                    self.call_proc_in(module, pi, Vec::new(), Vec::new(), Some(id))?;
                }
                if self.class_references()?.contains(&id) {
                    continue;
                }
                self.instances.remove(&id);
                self.statics.retain(|(owner, _, _, _), _| *owner != Some(id));
            }
            Err(self.fail(VbaError::with(7, "Too many cascading class finalizers")))
        })();
        self.collecting_classes = false;
        result
    }
    fn class_references(&self) -> X<BTreeSet<u64>> {
        self.scan_references().map(|scan| scan.classes)
    }
    fn scan_references(&self) -> X<References> {
        let mut scan = References::default();
        for s in self
            .globals
            .iter()
            .flat_map(|m| m.values())
            .chain(self.statics.values())
            .chain(self.instances.values().flat_map(|i| i.vars.values()))
            .chain(self.frames.iter().flat_map(|f| f.locals.values()))
        {
            scan.value(&s.try_borrow().map_err(|_| self.fail(VbaError::new(7)))?.value, 0).map_err(|e| self.fail(e))?;
        }
        for f in &self.frames {
            if let Some(id) = f.instance {
                scan.classes.insert(id);
            }
            for v in f.with.iter().map(|(v, _)| v).chain(f.consts.values()) {
                scan.value(v, 0).map_err(|e| self.fail(e))?;
            }
        }
        for (id, i) in &self.instances {
            if i.vars.values().any(|s| s.borrow().event_order.is_some_and(|o| o > 0)) {
                scan.classes.insert(*id);
            }
        }
        Ok(scan)
    }
}
#[derive(Default)]
struct References {
    classes: BTreeSet<u64>,
    seen: BTreeSet<(u8, usize)>,
    count: usize,
    bytes: usize,
}
impl References {
    fn value(&mut self, value: &Value, depth: usize) -> R<()> {
        self.count += 1;
        if self.count > 100_000 || depth > 64 {
            return Err(VbaError::with(7, "VBA object graph exceeds its scan limit"));
        }
        if let Value::Str(s) = value {
            self.bytes = self.bytes.saturating_add(s.len());
            if self.bytes > 4 << 20 {
                return Err(VbaError::with(7, "VBA class graph strings exceed 4 MiB"));
            }
        }
        match value {
            Value::Record(r) if self.seen.insert((3, Rc::as_ptr(r) as usize)) => {
                for s in r.fields.values() {
                    self.value(&s.try_borrow().map_err(|_| VbaError::new(7))?.value, depth + 1)?;
                }
            }
            Value::Object(Obj::Class(c)) => {
                self.classes.insert(c.id);
            }
            Value::Array(a) if self.seen.insert((0, Rc::as_ptr(a) as usize)) => {
                for v in &a.try_borrow().map_err(|_| VbaError::new(7))?.data {
                    self.value(v, depth + 1)?;
                }
            }
            Value::Object(Obj::Collection(c)) if self.seen.insert((1, Rc::as_ptr(c) as usize)) => {
                for (_, v) in c.try_borrow().map_err(|_| VbaError::new(7))?.iter() {
                    self.value(v, depth + 1)?;
                }
            }
            Value::Object(Obj::Dictionary(d)) if self.seen.insert((2, Rc::as_ptr(d) as usize)) => {
                for (k, v) in &d.try_borrow().map_err(|_| VbaError::new(7))?.entries {
                    self.value(k, depth + 1)?;
                    self.value(v, depth + 1)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fakehost::Book;
    use crate::host::{Host, HostError};
    #[derive(Default)]
    struct TestHost(Book);
    impl Host for TestHost {
        fn call(&mut self, method: &str, p: serde_json::Value) -> Result<serde_json::Value, HostError> {
            self.0.handle(method, &p).map_err(|(code, message, data)| HostError { code, message, data })
        }
    }
    fn run(it: &mut Interp<'_>, name: &str) -> Result<(), String> {
        let (m, p) = it.find(name)?;
        it.run(m, p).map_err(|f| f.text())
    }
    const COUNTER: &str = r#"
Private n As Long
Private peer As Counter
Private values(1 To 2) As Long
Public Label As String
Private Sub Class_Initialize()
 n=2
 Label="Counter"
 Module1.initialized=Module1.initialized+1
End Sub
Private Sub Class_Terminate()
 Module1.terminated=Module1.terminated+1
End Sub
Property Get Value() As Long
 Value=n
End Property
Property Let Value(ByVal amount As Long)
 n=amount
End Property
Property Get Related() As Counter
 Set Related=peer
End Property
Property Set Related(ByVal target As Counter)
 Set peer=target
End Property
Property Get Item(ByVal index As Long) As Long
 Item=values(index)
End Property
Property Let Item(ByVal index As Long, ByVal value As Long)
 values(index)=value
End Property
Sub Add(ByRef amount As Long, Optional ByVal factor As Long=1)
 n=n+amount*factor
 amount=amount+1
End Sub
Sub Tick()
 Static ticks As Long
 ticks=ticks+1
 n=n+ticks
End Sub
Private Sub Hidden()
 n=999
End Sub
"#;
    #[test]
    fn instances_properties_byref_identity_private_members_and_lifetime() {
        let prog = Program::new(&[
            ("Counter".into(), COUNTER.into()),
            (
                "Module1".into(),
                r#"
Public initialized As Long
Public terminated As Long
Sub Main()
 Dim a As Counter, b As Counter
 Dim amount As Long
 Set a=New Counter
 Set b=New Counter
 a.Value=10
 amount=3
 a.Add amount, factor:=2
 a.Item(1)=17
 Range("A1").Value=a.Value
 Range("B1").Value=b.Value
 Range("C1").Value=amount
 Range("D1").Value=a.Item(1)
 Range("E1").Value=TypeName(a)
 Range("F1").Value=(a Is b)
 Set a.Related=b
 Range("G1").Value=(a.Related Is b)
 Set b=Nothing
 Range("H1").Value=terminated
 Set a.Related=Nothing
 Range("I1").Value=terminated
 Set a=Nothing
 Range("J1").Value=terminated
End Sub
Sub BadField()
 Dim a As New Counter
 Range("A1").Value=a.n
End Sub
Sub BadMethod()
 Dim a As New Counter
 a.Hidden
End Sub
"#
                .into(),
            ),
        ]);
        let mut host = TestHost::default();
        let mut it = Interp::new(&prog, &mut host);
        it.register_classes(&["Counter".into()]);
        run(&mut it, "Module1.Main").unwrap();
        assert!(it.instances.is_empty());
        drop(it);
        for (at, value) in [
            ("A1", json!(16)),
            ("B1", json!(2)),
            ("C1", json!(4)),
            ("D1", json!(17)),
            ("E1", json!("Counter")),
            ("F1", json!(false)),
            ("G1", json!(true)),
            ("H1", json!(0)),
            ("I1", json!(1)),
            ("J1", json!(2)),
        ] {
            assert_eq!(host.0.get("Sheet1", at), value, "{at}");
        }
        let mut it = Interp::new(&prog, &mut host);
        it.register_classes(&["Counter".into()]);
        assert!(run(&mut it, "Module1.BadField").unwrap_err().contains("438"));
        assert!(run(&mut it, "Module1.BadMethod").unwrap_err().contains("438"));
    }
    #[test]
    fn checkpoints_keep_instances_aliases_cycles_and_per_instance_static_slots() {
        let prog = Program::new(&[
            ("Counter".into(), COUNTER.into()),
            (
                "Module1".into(),
                r#"
Public initialized As Long
Public terminated As Long
Private keep As Counter
Private alias As Object
Private other As Counter
Sub Init()
 Set keep=New Counter
 Set alias=keep
 Set other=New Counter
 Set keep.Related=keep
 keep.Item(2)=23
 keep.Tick
End Sub
Sub NextRun()
 keep.Tick
 other.Tick
 Range("A1").Value=keep.Value
 Range("B1").Value=other.Value
 Range("C1").Value=(keep Is alias)
 Range("D1").Value=(keep.Related Is keep)
 Range("E1").Value=initialized
 Range("F1").Value=keep.Item(2)
End Sub
"#
                .into(),
            ),
        ]);
        let mut host = TestHost::default();
        let state = {
            let mut it = Interp::new(&prog, &mut host);
            it.register_classes(&["Counter".into()]);
            run(&mut it, "Module1.Init").unwrap();
            it.export_state().unwrap()
        };
        let mut it = Interp::new(&prog, &mut host);
        it.register_classes(&["Counter".into()]);
        it.import_state(&state).unwrap();
        run(&mut it, "Module1.NextRun").unwrap();
        drop(it);
        for (at, value) in [("A1", json!(5)), ("B1", json!(3)), ("C1", json!(true)), ("D1", json!(true)), ("E1", json!(2)), ("F1", json!(23))] {
            assert_eq!(host.0.get("Sheet1", at), value, "{at}");
        }
    }
    #[test]
    fn auto_new_is_lazy_recreates_after_nothing_and_end_skips_terminate() {
        let prog = Program::new(&[
            ("Counter".into(), COUNTER.into()),
            (
                "Module1".into(),
                r#"
Public initialized As Long
Public terminated As Long
Private lazy As New Counter
Sub Main()
 Dim unused As New Counter
 Range("A1").Value=initialized
 Range("B1").Value=lazy.Value
 Set lazy=Nothing
 Range("C1").Value=terminated
 Range("D1").Value=lazy.Value
 Range("E1").Value=initialized
 End
End Sub
"#
                .into(),
            ),
        ]);
        let mut host = TestHost::default();
        let mut it = Interp::new(&prog, &mut host);
        it.register_classes(&["Counter".into()]);
        run(&mut it, "Module1.Main").unwrap();
        assert!(it.instances.is_empty());
        drop(it);
        for (at, value) in [("A1", json!(0)), ("B1", json!(2)), ("C1", json!(1)), ("D1", json!(2)), ("E1", json!(2))] {
            assert_eq!(host.0.get("Sheet1", at), value, "{at}");
        }
    }
}

#[cfg(test)]
mod default_tests {
    use super::*;
    #[test]
    fn exported_default_properties_support_let_get_and_indexed_syntax() {
        let p = Program::new(&[
            (
                "Box".into(),
                r#"
Private n As Long
Property Get Item(Optional ByVal index As Long=0) As Long
Attribute Item.VB_UserMemId = 0
 Item=n+index
End Property
Property Let Item(Optional ByVal index As Long=0,ByVal value As Long)
Attribute Item.VB_UserMemId = 0
 n=value-index
End Property
"#
                .into(),
            ),
            (
                "M".into(),
                r#"
Sub Main()
 Dim b As New Box
 b=7
 Range("A1").Value=b+2
 b(3)=15
 Range("B1").Value=b(1)
 Range("C1").Value=TypeName(b)
 Range("D1").Value=IsObject(b)
End Sub"#
                    .into(),
            ),
        ]);
        let mut host = crate::tests::FakeHost(crate::fakehost::Book::default());
        let mut it = Interp::new(&p, &mut host);
        it.register_classes(&["Box".into()]);
        let (m, n) = it.find("M.Main").unwrap();
        it.run(m, n).unwrap();
        drop(it);
        assert_eq!(host.0.get("Sheet1", "A1"), json!(9));
        assert_eq!(host.0.get("Sheet1", "B1"), json!(13));
        assert_eq!(host.0.get("Sheet1", "C1"), json!("Box"));
        assert_eq!(host.0.get("Sheet1", "D1"), json!(true));
    }
}

#[cfg(test)]
mod allocation_tests {
    use super::*;
    #[test]
    fn aggregate_module_arrays_are_refused_before_large_allocation() {
        let p =
            Program::new(&[("M".into(), "Dim first(0 To 999999) As Long\nDim second(0 To 999999) As Long\nSub Main()\nRange(\"A1\").Value=1\nEnd Sub".into())]);
        let mut host = crate::tests::FakeHost(crate::fakehost::Book::default());
        let mut it = Interp::new(&p, &mut host);
        let (m, n) = it.find("M.Main").unwrap();
        assert_eq!(it.run(m, n).unwrap_err().number, 7);
    }
}
