use super::*;
use crate::{
    fakehost::Book,
    tests::{FakeHost, big_stack},
};
#[test]
fn packed_ansi_strings_survive_typed_slots_byte_assignment_and_checkpoint() {
    big_stack(|| {
        let source = r#"Private saved As String
Sub Main()
 Dim bytes() As Byte
 saved=StrConv(String:="abc",Conversion:=vbFromUnicode)
 Range("A1").Value=VarType(saved)
 Range("A2").Value=LenB(saved)
 Range("A3").Value=Len(saved)
 bytes=saved
 Range("A4").Value=UBound(bytes)
 Range("A5").Value=bytes(2)
 Range("A6").Value=StrConv(bytes,vbUnicode)
End Sub
Sub Again()
 Range("B1").Value=StrConv(saved,vbUnicode)
 Range("B2").Value=LenB(saved)
End Sub"#;
        let p = Program::new(&[("M".into(), source.into())]);
        let mut h = FakeHost(Book::default());
        let state = {
            let mut it = Interp::new(&p, &mut h);
            let (m, f) = it.find("Main").unwrap();
            it.run(m, f).unwrap();
            it.export_state().unwrap()
        };
        assert_eq!(state["version"], 22);
        assert!(state.to_string().contains("bstr"));
        let mut it = Interp::new(&p, &mut h);
        it.import_state(&state).unwrap();
        let (m, f) = it.find("Again").unwrap();
        it.run(m, f).unwrap();
        drop(it);
        for (at, v) in [
            ("A1", json!(8)),
            ("A2", json!(3)),
            ("A3", json!(1)),
            ("A4", json!(2)),
            ("A5", json!(99)),
            ("A6", json!("abc")),
            ("B1", json!("abc")),
            ("B2", json!(3)),
        ] {
            assert_eq!(h.0.get("Sheet1", at), v, "{at}");
        }
        let mut it = Interp::new(&p, &mut h);
        it.import_state(&state).unwrap();
        let before = it.export_state().unwrap();
        for payload in [json!(["bstr", "???"]), json!(["bstr", "YQ==", "extra"])] {
            let mut forged = state.clone();
            forged["globals"][0][2][2] = payload;
            assert!(it.import_state(&forged).is_err());
            assert_eq!(it.export_state().unwrap(), before);
        }
        let mut old = state.clone();
        old["version"] = json!(18);
        assert!(it.import_state(&old).is_err());
    });
}

#[test]
fn regional_strconv_named_arguments_and_byte_arrays() {
    big_stack(|| {
        let source = r#"Sub Main()
 Dim b() As Byte
 b=StrConv(String:="ação",Conversion:=vbFromUnicode,LCID:=1046)
 Range("A1").Value=b(1)
 Range("A2").Value=StrConv(b,vbUnicode + vbUpperCase,1046)
 Range("A3").Value=StrConv("Łódź",vbUpperCase,1045)
 Range("A4").Value=StrConv("izmir",vbProperCase,1055)
End Sub"#;
        let p = Program::new(&[("M".into(), source.into())]);
        let mut h = FakeHost(Book::default());
        let mut it = Interp::new(&p, &mut h);
        let (m, f) = it.find("Main").unwrap();
        it.run(m, f).unwrap();
        drop(it);
        for (addr, expected) in [("A1", json!(231)), ("A2", json!("AÇÃO")), ("A3", json!("ŁÓDŹ")), ("A4", json!("İzmir"))] {
            assert_eq!(h.0.get("Sheet1", addr), expected);
        }
    });
}
