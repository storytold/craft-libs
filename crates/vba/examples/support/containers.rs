//! Original synthetic nested MS-OFORMS/FRX fixture, authored from the public spec.
#![allow(dead_code)]
use super::native_fixture as flat;
use flat::{caption_control, dword, pad, record, site, string, text_props, word};
use std::io::{Cursor, Write};

pub const NAME: &str = "NativeContainer";
pub const CODE: &str = r#"Option Explicit
Private Sub Save_Click()
 Range("A2").Value = CDbl(Amount.Value)
End Sub
Private Sub Tabs_Change()
 Range("A1").Value = Tabs.Value
End Sub
Private Sub Confirm_Click()
 Range("A3").Value = "Binary form confirmed"
End Sub
Private Sub Add_Click()
 Range("A4").Value = "Product added"
End Sub
Public Sub Abrir()
 Me.Show vbModeless
End Sub
Public Sub Inspecionar()
 Range("B1").Value = Me.Controls.Count
 Range("C1").Value = Tabs.Pages(0).Name
 Range("D1").Value = Group.Controls.Count
 Range("E1").Value = Tabs.Pages.Count
End Sub
"#;
pub fn frm(offset: usize) -> String {
    format!(
        "VERSION 5.00\nBegin {{C62A69F0-16DC-11CE-9E98-00AA00574A4F}} {NAME}\n Caption = \"Binary container demo\"\n OleObjectBlob = \"{NAME}.frx\":{offset:04X}\nEnd\nAttribute VB_Name = \"{NAME}\"\n{CODE}"
    )
}
fn parent_site(name: &str, id: u32, class: u16, x: u32, y: u32) -> Vec<u8> {
    let (len, text) = string(name);
    let mut b = Vec::new();
    dword(&mut b, (1 << 0) | (1 << 2) | (1 << 4) | (1 << 7) | (1 << 8));
    dword(&mut b, len);
    dword(&mut b, id);
    dword(&mut b, 0x40023);
    word(&mut b, class);
    pad(&mut b);
    b.extend(text);
    dword(&mut b, x);
    dword(&mut b, y);
    record(0, b)
}
fn form(caption: &str, width: u32, height: u32, children: Vec<Vec<u8>>) -> Vec<u8> {
    let (len, text) = string(caption);
    let mut b = Vec::new();
    dword(&mut b, (1 << 10) | (1 << 19) | (1 << 27));
    dword(&mut b, len);
    dword(&mut b, 65536);
    dword(&mut b, width);
    dword(&mut b, height);
    b.extend(text);
    let mut f = record(0x0400, b);
    word(&mut f, 0);
    dword(&mut f, children.len() as u32);
    let mut sites = Vec::new();
    for _ in &children {
        sites.extend([0, 1]);
    }
    pad(&mut sites);
    for s in children {
        sites.extend(s);
    }
    dword(&mut f, sites.len() as u32);
    f.extend(sites);
    f
}
fn array(values: &[&str]) -> Vec<u8> {
    let mut out = Vec::new();
    for value in values {
        let (bytes, s) = string(value);
        let encoded = if bytes & 0x80000000 != 0 { bytes } else { bytes / 2 };
        dword(&mut out, encoded);
        out.extend(s);
    }
    out
}
pub fn streams() -> Vec<(String, Vec<u8>)> {
    let save = caption_control("Write amount");
    let confirm = caption_control("Confirm binary form");
    let add = caption_control("Add product");
    // Extract the original synthetic TextBox through an independent single-control
    // fixture: construct its MorphData defaults directly here.
    let (len, text) = string("21");
    let mut b = Vec::new();
    dword(&mut b, (1 << 8) | (1 << 22) | (1 << 31));
    dword(&mut b, 0);
    dword(&mut b, len);
    dword(&mut b, 3500);
    dword(&mut b, 750);
    b.extend(text);
    let mut amount = record(0x0200, b);
    amount.extend(text_props());
    let captions = array(&["Summary", "Products"]);
    let names = array(&["Summary", "Products"]);
    let mut b = Vec::new();
    dword(&mut b, (1 << 0) | (1 << 4) | (1 << 5) | (1 << 17) | (1 << 19));
    dword(&mut b, 0);
    dword(&mut b, captions.len() as u32);
    dword(&mut b, names.len() as u32);
    dword(&mut b, 14000);
    dword(&mut b, 9000);
    b.extend(captions);
    b.extend(names);
    let mut tabs = record(0x0200, b);
    tabs.extend(text_props());
    let mut x = Vec::new();
    for _ in 0..3 {
        x.extend(record(0x0200, vec![0; 4]));
    }
    let mut b = Vec::new();
    dword(&mut b, 6);
    dword(&mut b, 2);
    dword(&mut b, 2);
    x.extend(record(0x0200, b));
    dword(&mut x, 4);
    dword(&mut x, 3); // order differs from physical sites
    vec![
        ("/f".into(), form("Binary container demo", 24000, 16000, vec![parent_site("Group", 1, 14, 500, 500), parent_site("Tabs", 2, 57, 8500, 500)])),
        ("/o".into(), vec![]),
        ("/i01/f".into(), form("Amount", 7000, 7000, vec![site("Amount", 1, 23, amount.len(), 500, 900), site("Save", 2, 17, save.len(), 500, 2300)])),
        ("/i01/o".into(), [amount, save].concat()),
        (
            "/i02/f".into(),
            form(
                "",
                14000,
                13000,
                vec![site("InternalTabs", 0, 18, tabs.len(), 0, 0), parent_site("Products", 3, 7, 0, 0), parent_site("Summary", 4, 7, 0, 0)],
            ),
        ),
        ("/i02/o".into(), tabs),
        ("/i02/x".into(), x),
        ("/i02/i03/f".into(), form("Products", 14000, 12000, vec![site("Add", 1, 17, add.len(), 500, 1000)])),
        ("/i02/i03/o".into(), add),
        ("/i02/i04/f".into(), form("Summary", 14000, 12000, vec![site("Confirm", 1, 17, confirm.len(), 500, 1000)])),
        ("/i02/i04/o".into(), confirm),
    ]
}
pub fn frx(prefix: usize, offset: usize) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut cf = cfb::CompoundFile::create(Cursor::new(Vec::new()))?;
    for (path, bytes) in streams() {
        if let Some((parent, _)) = path.rsplit_once('/')
            && !parent.is_empty()
        {
            cf.create_storage_all(parent)?;
        }
        cf.create_stream(&path)?.write_all(&bytes)?;
    }
    cf.flush()?;
    let mut out = vec![0; prefix + offset];
    out.extend(cf.into_inner().into_inner());
    Ok(out)
}
