//! Original synthetic MS-OFORMS fixture. No Office-produced files or assets.
use std::io::{Cursor, Read, Write};

pub(super) fn dword(out: &mut Vec<u8>, n: u32) {
    out.extend_from_slice(&n.to_le_bytes());
}
pub(super) fn word(out: &mut Vec<u8>, n: u16) {
    out.extend_from_slice(&n.to_le_bytes());
}
pub(super) fn pad(out: &mut Vec<u8>) {
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}
pub(super) fn string(s: &str) -> (u32, Vec<u8>) {
    let compressed = s.chars().all(|c| (c as u32) <= 255) && !s.is_empty();
    let mut bytes = if compressed { s.chars().map(|c| c as u8).collect::<Vec<_>>() } else { s.encode_utf16().flat_map(u16::to_le_bytes).collect() };
    let count = bytes.len() as u32 | if compressed { 0x80000000 } else { 0 };
    pad(&mut bytes);
    (count, bytes)
}
pub(super) fn record(version: u16, body: Vec<u8>) -> Vec<u8> {
    let mut out = Vec::new();
    word(&mut out, version);
    word(&mut out, body.len() as u16);
    out.extend(body);
    out
}
pub(super) fn text_props() -> Vec<u8> {
    record(0x0200, vec![0, 0, 0, 0])
}
pub(super) fn caption_control(caption: &str) -> Vec<u8> {
    let (len, text) = string(caption);
    let mut b = Vec::new();
    dword(&mut b, (1 << 3) | (1 << 5));
    dword(&mut b, len);
    b.extend(text);
    dword(&mut b, 3500);
    dword(&mut b, 750);
    let mut out = record(0x0200, b);
    out.extend(text_props());
    out
}
fn morph(style: u8, value: &str, caption: &str) -> Vec<u8> {
    let (len, value) = string(value);
    let (clen, caption) = string(caption);
    let mut b = Vec::new();
    // Only non-default scalar/string properties are persisted; Size and reserved bit 31 are mandatory.
    let mut mask = (1 << 8) | (1 << 31);
    if style != 1 {
        mask |= 1 << 6;
    }
    if !value.is_empty() {
        mask |= 1 << 22;
    }
    if !caption.is_empty() {
        mask |= 1 << 23;
    }
    dword(&mut b, mask);
    dword(&mut b, 0);
    if style != 1 {
        b.push(style);
    }
    if !value.is_empty() {
        pad(&mut b);
        dword(&mut b, len);
    }
    if !caption.is_empty() {
        pad(&mut b);
        dword(&mut b, clen);
    }
    pad(&mut b);
    dword(&mut b, 4500);
    dword(&mut b, if style == 2 { 2200 } else { 750 });
    b.extend(value);
    b.extend(caption);
    let mut out = record(0x0200, b);
    out.extend(text_props());
    out
}
pub(super) fn site(name: &str, id: u32, class: u16, n: usize, x: u32, y: u32) -> Vec<u8> {
    let (len, name) = string(name);
    let mut b = Vec::new();
    dword(&mut b, (1 << 0) | (1 << 2) | (1 << 5) | (1 << 7) | (1 << 8));
    dword(&mut b, len);
    dword(&mut b, id);
    dword(&mut b, n as u32);
    word(&mut b, class);
    pad(&mut b);
    b.extend(name);
    dword(&mut b, x);
    dword(&mut b, y);
    record(0, b)
}
pub fn streams(unsupported: bool) -> (Vec<u8>, Vec<u8>) {
    let controls = [
        ("Heading", if unsupported { 27 } else { 21 }, caption_control("Café — pedido"), 500, 300),
        ("Amount", 23, morph(1, "21", ""), 500, 1300),
        ("Save", 17, caption_control("Save to A2"), 5500, 1300),
        ("Confirm", 26, morph(4, "1", "Confirmed"), 5500, 2400),
        ("Choices", 25, morph(3, "Retail", ""), 500, 2500),
        ("Tags", 24, morph(2, "", ""), 500, 3800),
    ];
    let (len, caption) = string("Native UserForm");
    let mut b = Vec::new();
    dword(&mut b, (1 << 10) | (1 << 19) | (1 << 20) | (1 << 27));
    dword(&mut b, len);
    word(&mut b, 0xffff);
    pad(&mut b);
    dword(&mut b, 65536); // DrawBuffer: required range 16000..1048576 (§2.5.21).
    dword(&mut b, 10583);
    dword(&mut b, 8467);
    b.extend(caption);
    let mut f = record(0x0400, b);
    // FormFont GUID for StdFont, then its unaligned 11-byte header and ASCII name.
    f.extend([0x03, 0x52, 0xe3, 0x0b, 0x91, 0x8f, 0xce, 0x11, 0x9d, 0xe3, 0, 0xaa, 0, 0x4b, 0xb8, 0x51]);
    f.push(1);
    word(&mut f, 0);
    f.push(0);
    word(&mut f, 400);
    dword(&mut f, 100000);
    f.push(5);
    f.extend(b"Arial");
    word(&mut f, 0);
    dword(&mut f, controls.len() as u32);
    let mut sites = vec![0, 0x80 | controls.len() as u8, 1, 0]; // one compressed depth/type run, padded to four bytes
    let mut objects = Vec::new();
    for (i, (name, class, data, x, y)) in controls.iter().enumerate() {
        sites.extend(site(name, i as u32 + 1, *class, data.len(), *x, *y));
        objects.extend_from_slice(data);
    }
    dword(&mut f, sites.len() as u32);
    f.extend(sites);
    (f, objects)
}
pub fn project(unsupported: bool) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut p = craft_vba::ovba::Project::new();
    p.set_module(
        "Entry",
        r#"Private Sub UserForm_Initialize()
    Amount.Value = "21"
    Tags.AddItem "Coffee"
    Tags.AddItem "Tea"
    Tags.ListIndex = 1
End Sub
Private Sub Save_Click()
    Range("A2").Value = CDbl(Amount.Value)
    Range("C2").Value = Tags.Value
End Sub
Private Sub Amount_Change()
    Range("D2").Value = CDbl(Amount.Value) * 2
End Sub"#,
    )?;
    if let Some(m) = p.modules.iter_mut().find(|m| m.name == "Entry") {
        m.kind = craft_vba::ovba::ModuleKind::Class;
    }
    p.set_module("Module1", "Sub OpenEntry()\n Entry.Show vbModeless\nEnd Sub\nSub Plain()\n Range(\"Z1\").Value = 9\nEnd Sub")?;
    let mut c = cfb::CompoundFile::open(Cursor::new(p.write()?))?;
    let mut text = String::new();
    c.open_stream("/PROJECT")?.read_to_string(&mut text)?;
    c.create_stream("/PROJECT")?.write_all(text.replace("Class=Entry\r\n", "BaseClass=Entry\r\n").as_bytes())?;
    c.create_storage("/Entry")?;
    let (f, o) = streams(unsupported);
    c.create_stream("/Entry/f")?.write_all(&f)?;
    c.create_stream("/Entry/o")?.write_all(&o)?;
    c.flush()?;
    Ok(c.into_inner().into_inner())
}
