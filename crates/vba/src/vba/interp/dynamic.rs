//! VBA late binding. Reuse the ordinary member dispatcher and the isolated COM broker.
#[cfg(test)]
use super::{Failure, Program, json};

use super::{ArgVal, Interp, Obj, ProcKind, Rc, RefCell, Value, VbaError, X};

impl Interp<'_> {
    /// The existing CreateObject rules, shared by GetObject("", Class).
    pub(super) fn create_automation_object(&mut self, name: &str) -> X<Value> {
        if name.eq_ignore_ascii_case("Scripting.Dictionary") {
            return Ok(Value::Object(Obj::Dictionary(Rc::new(RefCell::new(super::super::dictionary::Dictionary::default())))));
        }
        if name.to_ascii_lowercase().starts_with("adodb.")
            && let Some(kind) = crate::ado::kind(name)
        {
            let flushed = self.model.flush(self.host);
            self.x(flushed)?;
            let value = crate::ado::create(self.host, kind, name);
            return self.x(value);
        }
        let flushed = self.model.flush(self.host);
        self.x(flushed)?;
        let result = crate::com::create(self.host, name);
        self.x(result)
    }
    /// `CallByName(object, procname, vbMethod|vbGet|vbLet|vbSet, ParamArray args())`.
    pub(super) fn call_by_name(&mut self, vals: &[Value], named: &[(String, Value)]) -> X<Value> {
        if !named.is_empty() {
            return Err(self.fail(VbaError::new(448)));
        }
        let [target, procedure, kind, parameters @ ..] = vals else {
            return Err(self.fail(VbaError::new(449)));
        };
        if [target, procedure, kind].iter().any(|v| matches!(v, Value::Missing)) {
            return Err(self.fail(VbaError::new(449)));
        }
        let obj = match target {
            Value::Object(obj) => obj.clone(),
            Value::Nothing => return Err(self.fail(VbaError::new(91))),
            _ => return Err(self.fail(VbaError::new(424))),
        };
        let name = self.x(procedure.to_str())?;
        if name.is_empty() {
            return Err(self.fail(VbaError::new(5)));
        }
        let call_type = self.x(kind.to_i32())?;
        let args = parameters.to_vec();
        if !matches!(call_type, 1 | 2 | 4 | 8) {
            return Err(self.fail(VbaError::new(5)));
        }
        if let Obj::Class(c) = &obj
            && c.interface.is_none()
        {
            let module = self.instances.get(&c.id).map(|i| i.module).ok_or_else(|| self.fail(VbaError::new(91)))?;
            let definition = self.prog.modules.get(module).ok_or_else(|| self.fail(VbaError::new(438)))?;
            let procedure = definition.procs.iter().any(|p| {
                p.public
                    && p.name.eq_ignore_ascii_case(&name)
                    && match call_type {
                        1 => matches!(p.kind, ProcKind::Sub | ProcKind::Function),
                        2 => p.kind == ProcKind::PropertyGet,
                        4 => p.kind == ProcKind::PropertyLet,
                        8 => p.kind == ProcKind::PropertySet,
                        _ => false,
                    }
            });
            let field = call_type != 1 && definition.vars.iter().any(|(d, public)| *public && d.name.eq_ignore_ascii_case(&name));
            if !procedure && !field {
                return Err(self.fail(VbaError::new(438)));
            }
        }

        if matches!(obj, Obj::Dictionary(_)) {
            let property = matches!(name.to_ascii_lowercase().as_str(), "item" | "count" | "comparemode");
            if call_type == 1 && property || call_type == 2 && !property {
                return Err(self.fail(VbaError::new(438)));
            }
        }
        match call_type {
            1 | 2 => {
                // For project classes, the call type must select the right procedure kind.
                // An ordinary `.Name` lookup accepts both, which is not correct here.
                if let Obj::Class(c) = &obj
                    && let Some(interface) = &c.interface
                {
                    let kind = if call_type == 2 { Some(ProcKind::PropertyGet) } else { None };
                    let (module, procedure) = self.interface_proc(c.id, interface, &name, kind)?;
                    let proc = self.prog.modules.get(module).and_then(|m| m.procs.get(procedure)).ok_or_else(|| self.fail(VbaError::new(438)))?;
                    if call_type == 1 && !matches!(proc.kind, ProcKind::Sub | ProcKind::Function) {
                        return Err(self.fail(VbaError::new(438)));
                    }
                    return self.call_proc_in(module, procedure, args.into_iter().map(ArgVal::Val).collect(), Vec::new(), Some(c.id));
                }
                if let Obj::Com(c) = &obj {
                    let flushed = self.model.flush(self.host);
                    self.x(flushed)?;
                    let result = crate::com::member_typed(self.host, c, &name, &args, call_type);
                    return self.x(result);
                }
                self.member(Value::Object(obj), &name, args, Vec::new())
            }
            4 | 8 => {
                let (value, indexes) = args.split_last().ok_or_else(|| self.fail(VbaError::new(449)))?;
                if call_type == 8 && !matches!(value, Value::Object(_) | Value::Nothing) {
                    return Err(self.fail(VbaError::new(424)));
                }
                self.member_assign(Value::Object(obj), &name, indexes.to_vec(), value.clone(), call_type == 8)?;
                Ok(Value::Empty)
            }
            _ => Err(self.fail(VbaError::new(5))),
        }
    }

    /// `GetObject(, class)` attaches to a running COM object; `GetObject("", class)`
    /// explicitly creates a new instance. File monikers are not silently treated
    /// as ProgIDs: their activation/authorization semantics differ.
    pub(super) fn get_object(&mut self, vals: &[Value], named: &[(String, Value)]) -> X<Value> {
        if vals.len() > 2 {
            return Err(self.fail(VbaError::new(450)));
        }
        let mut pathname = vals.first().cloned().unwrap_or(Value::Missing);
        let mut class = vals.get(1).cloned().unwrap_or(Value::Missing);
        let mut path_seen = !vals.is_empty() && !matches!(pathname, Value::Missing);
        let mut class_seen = vals.len() > 1 && !matches!(class, Value::Missing);
        for (key, value) in named {
            match key.to_ascii_lowercase().as_str() {
                "pathname" if !path_seen => {
                    pathname = value.clone();
                    path_seen = true;
                }
                "class" if !class_seen => {
                    class = value.clone();
                    class_seen = true;
                }
                "pathname" | "class" => return Err(self.fail(VbaError::new(450))),
                _ => return Err(self.fail(VbaError::new(448))),
            }
        }
        if matches!(pathname, Value::Missing) && matches!(class, Value::Missing) {
            return Err(self.fail(VbaError::new(449)));
        }
        let path = if matches!(pathname, Value::Missing) { None } else { Some(self.x(pathname.to_str())?) };
        let progid = if matches!(class, Value::Missing) { None } else { Some(self.x(class.to_str())?) };
        if let Some(path) = path.as_deref().filter(|p| !p.is_empty()) {
            let flushed = self.model.flush(self.host);
            self.x(flushed)?;
            let result = crate::com::bind(self.host, path, progid.as_deref().filter(|s| !s.is_empty()));
            return self.x(result);
        }
        let Some(progid) = progid.filter(|s| !s.is_empty()) else {
            return Err(self.fail(VbaError::with(445, "GetObject by file association needs an explicitly authorized COM class")));
        };
        if path.as_deref() == Some("") {
            return self.create_automation_object(&progid);
        }
        let flushed = self.model.flush(self.host);
        self.x(flushed)?;
        let result = crate::com::attach(self.host, &progid);
        self.x(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        fakehost::Book,
        tests::{FakeHost, big_stack},
    };

    fn run(sources: Vec<(String, String)>, classes: &[String]) -> Result<Book, Failure> {
        let classes = classes.to_vec();
        big_stack(move || {
            let p = Program::new(&sources);
            let mut host = FakeHost(Book::default());
            let mut it = Interp::new(&p, &mut host);
            it.register_classes(&classes);
            let (m, f) = it.find("Main").map_err(|e| Failure { number: 0, message: e, module: "M".into(), line: 0, compile: true })?;
            it.run(m, f)?;
            drop(it);
            Ok(host.0)
        })
    }
    fn module(source: &str) -> Vec<(String, String)> {
        vec![("M".into(), source.into())]
    }
    #[test]
    fn call_by_name_uses_existing_host_and_dictionary_members() {
        let b = run(
            module(
                r#"Sub Main()
Dim d As Object
Set d=CreateObject("Scripting.Dictionary")
CallByName d, "Add", vbMethod, "abc", 12
Dim fromGet As Object
Set fromGet=GetObject("", "Scripting.Dictionary")
fromGet.Add "new", 7
Range("C1").Value=fromGet.Item("new")
Range("A1").Value=CallByName(d, "Item", vbGet, "abc")
CallByName d, "Item", vbLet, "abc", 29
Range("A2").Value=CallByName(d, "Item", vbGet, "abc")
CallByName Range("B1"), "Value", vbLet, 73
Range("B2").Value=CallByName(Range("B1"), "Value", vbGet)
End Sub"#,
            ),
            &[],
        )
        .unwrap();
        assert_eq!(b.get("Sheet1", "C1"), json!(7));
        assert_eq!(b.get("Sheet1", "A1"), json!(12));
        assert_eq!(b.get("Sheet1", "A2"), json!(29));
        assert_eq!(b.get("Sheet1", "B1").as_f64(), Some(73.));
        assert_eq!(b.get("Sheet1", "B2").as_f64(), Some(73.));
    }
    #[test]
    fn call_by_name_class_respects_method_get_let_set_and_errors() {
        let main = r#"Sub Main()
Dim c As Counter, other As Counter, result As Object
Set c=New Counter
Set other=New Counter
CallByName c, "Amount", vbLet, 8
Range("A1").Value=CallByName(c, "Amount", vbGet)
Range("A2").Value=CallByName(c, "Increment", vbMethod, 3)
CallByName c, "Linked", vbSet, other
Set result=CallByName(c, "Linked", vbGet)
Range("A3").Value=(result Is other)
On Error Resume Next
CallByName c, "Increment", vbGet, 1
Range("A4").Value=Err.Number
Err.Clear
CallByName c, "Amount", 3
Range("A5").Value=Err.Number
Err.Clear
CallByName c, "Linked", vbSet, 9
Range("A6").Value=Err.Number
End Sub"#;
        let counter = r#"Private number As Long
Private companion As Counter
Public Property Get Amount() As Long
Amount=number
End Property
Public Property Let Amount(ByVal v As Long)
number=v
End Property
Public Function Increment(ByVal amount As Long) As Long
number=number+amount
Increment=number
End Function
Public Property Set Linked(ByVal value As Counter)
Set companion=value
End Property
Public Property Get Linked() As Counter
Set Linked=companion
End Property"#;
        let b = run(vec![("M".into(), main.into()), ("Counter".into(), counter.into())], &["Counter".into()]).unwrap();
        for (cell, expected) in [("A1", json!(8)), ("A2", json!(11)), ("A3", json!(true)), ("A4", json!(438)), ("A5", json!(5)), ("A6", json!(424))] {
            assert_eq!(b.get("Sheet1", cell), expected, "{cell}");
        }
    }
    #[test]
    fn get_object_never_activates_an_unapproved_file_or_fabricates_a_running_object() {
        let b = run(
            module(
                r#"Sub Main()
On Error Resume Next
Dim o As Object
Set o=GetObject("C:\unapproved.xlsm", "Excel.Application")
Range("A1").Value=Err.Number
Err.Clear
Set o=GetObject()
Range("A2").Value=Err.Number
Err.Clear
Set o=GetObject(, "Not.Authorized")
Range("A3").Value=Err.Number
End Sub"#,
            ),
            &[],
        )
        .unwrap();
        assert_eq!(b.get("Sheet1", "A1"), json!(440));
        assert_eq!(b.get("Sheet1", "A2"), json!(449));
        // The fake host has no COM grant and must not return a fake object.
        assert_eq!(b.get("Sheet1", "A3"), json!(440));
    }

    #[test]
    fn dynamic_indexed_properties_objects_and_dispatch_errors() {
        let main = r#"Sub Main()
Dim c As Indexed, other As Indexed, result As Object, d As Object
Set c=New Indexed
Set other=New Indexed
CallByName c, "Item", vbLet, 2, 41
Range("A1").Value=CallByName(c, "Item", vbGet, 2)
CallByName c, "Link", vbSet, 2, other
Set result=CallByName(c, "Link", vbGet, 2)
Range("A2").Value=(result Is other)
CallByName c, "Link", vbSet, 2, Nothing
Set result=CallByName(c, "Link", vbGet, 2)
Range("A3").Value=(result Is Nothing)
Set d=CreateObject("Scripting.Dictionary")
On Error Resume Next
CallByName d, "Add", vbGet, "x", 1
Range("A4").Value=Err.Number
Err.Clear
CallByName d, "Count", vbMethod
Range("A5").Value=Err.Number
Err.Clear
CallByName c, "Missing", vbMethod
Range("A6").Value=Err.Number
Err.Clear
CallByName Nothing, "Item", vbGet
Range("A7").Value=Err.Number
End Sub"#;
        let class = r#"Private numbers(1 To 2) As Long
Private links(1 To 2) As Indexed
Public Property Get Item(ByVal index As Long) As Long
Item=numbers(index)
End Property
Public Property Let Item(ByVal index As Long, ByVal value As Long)
numbers(index)=value
End Property
Public Property Get Link(ByVal index As Long) As Indexed
Set Link=links(index)
End Property
Public Property Set Link(ByVal index As Long, ByVal value As Indexed)
Set links(index)=value
End Property"#;
        let book = run(vec![("M".into(), main.into()), ("Indexed".into(), class.into())], &["Indexed".into()]).unwrap();
        for (cell, expected) in
            [("A1", json!(41)), ("A2", json!(true)), ("A3", json!(true)), ("A4", json!(438)), ("A5", json!(438)), ("A6", json!(438)), ("A7", json!(91))]
        {
            assert_eq!(book.get("Sheet1", cell), expected, "{cell}");
        }
    }

    #[test]
    fn dynamic_interface_dispatch_checks_get_against_method() {
        let main = r#"Sub Main()
Dim c As Counter, i As ICounter
Set c=New Counter
Set i=c
Range("A1").Value=CallByName(i,"Next",vbMethod,5)
Range("A2").Value=CallByName(i,"Amount",vbGet)
On Error Resume Next
CallByName i,"Next",vbGet,1
Range("A3").Value=Err.Number
Err.Clear
CallByName i,"Amount",vbMethod
Range("A4").Value=Err.Number
End Sub"#;
        let interface = "Public Function Next(ByVal value As Long) As Long\nEnd Function\nPublic Property Get Amount() As Long\nEnd Property";
        let class = "Implements ICounter\nPrivate n As Long\nPrivate Function ICounter_Next(ByVal value As Long) As Long\nn=n+value\nICounter_Next=n\nEnd Function\nPrivate Property Get ICounter_Amount() As Long\nICounter_Amount=n\nEnd Property";
        let book = run(
            vec![("M".into(), main.into()), ("ICounter".into(), interface.into()), ("Counter".into(), class.into())],
            &["Counter".into(), "ICounter".into()],
        )
        .unwrap();
        for (cell, n) in [("A1", 5), ("A2", 5), ("A3", 438), ("A4", 438)] {
            assert_eq!(book.get("Sheet1", cell), json!(n));
        }
    }
    #[test]
    fn qualified_intrinsics_and_vbcalltype_declarations() {
        let book = run(
            module(
                r#"Sub Main()
Dim d As Object, mode As VbCallType
Set d=VBA.GetObject("","Scripting.Dictionary")
mode=vbMethod
VBA.CallByName d,"Add",mode,"key",12
mode=vbGet
Range("A1").Value=VBA.CallByName(d,"Count",mode)
Range("A2").Value=VBA.CallByName(d,"Item",mode,"key")
End Sub"#,
            ),
            &[],
        )
        .unwrap();
        assert_eq!(book.get("Sheet1", "A1"), json!(1));
        assert_eq!(book.get("Sheet1", "A2"), json!(12));
    }
    #[test]
    fn dynamic_calls_cannot_expose_private_members_even_inside_the_class() {
        let main = "Sub Main()\nDim c As Hidden\nSet c=New Hidden\nRange(\"A1\").Value=CallByName(c,\"TryCall\",vbMethod)\nRange(\"A2\").Value=CallByName(c,\"TryPut\",vbMethod)\nEnd Sub";
        let class = r#"Public Function TryCall() As Long
On Error Resume Next
CallByName Me,"Secret",vbMethod
TryCall=Err.Number
End Function
Public Function TryPut() As Long
On Error Resume Next
CallByName Me,"SecretValue",vbLet,3
TryPut=Err.Number
End Function
Private Sub Secret()
End Sub
Private Property Let SecretValue(ByVal n As Long)
End Property"#;
        let book = run(vec![("M".into(), main.into()), ("Hidden".into(), class.into())], &["Hidden".into()]).unwrap();
        assert_eq!(book.get("Sheet1", "A1"), json!(438));
        assert_eq!(book.get("Sheet1", "A2"), json!(438));
    }
}
