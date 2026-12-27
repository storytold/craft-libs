use super::*;
#[path = "../../examples/support/native.rs"]
mod native_fixture;

#[test]
fn flat_native_form_decodes_all_six_controls_and_unicode() {
    let (f, o) = native_fixture::streams(false);
    let form = parse("Entry", &f, &o).unwrap();
    assert_eq!(form["controls"].as_array().unwrap().len(), 6);
    assert_eq!(form["controls"][0]["caption"], "Café — pedido");
    assert_eq!(form["controls"][1]["value"], "21");
    assert_eq!(form["controls"][3]["value"], true);
    assert_eq!(form["controls"][4]["value"], "Retail");
    assert_eq!(form["controls"][5]["kind"], "ListBox");
    assert!((form["width"].as_f64().unwrap() - 300.0).abs() < 0.1);
}
#[test]
fn all_truncations_and_mutated_binary_inputs_return_without_panicking() {
    let (f, o) = native_fixture::streams(false);
    for n in 0..f.len() {
        assert!(parse("Entry", &f[..n], &o).is_err(), "f cut at {n}");
    }
    for n in 0..o.len() {
        assert!(parse("Entry", &f, &o[..n]).is_err(), "o cut at {n}");
    }
    for i in 0..f.len() {
        for b in [0, 255] {
            let mut bad = f.clone();
            bad[i] = b;
            let _ = parse("Entry", &bad, &o);
        }
    }
    for i in 0..o.len() {
        for b in [0, 255] {
            let mut bad = o.clone();
            bad[i] = b;
            let _ = parse("Entry", &f, &bad);
        }
    }
}
#[test]
fn malformed_masks_names_and_oversized_records_are_refused() {
    let (mut f, o) = native_fixture::streams(false);
    f[4] |= 1;
    assert!(parse("Entry", &f, &o).is_err());
    assert!(parse("bad-name", &[], &[]).is_err());
    assert!(parse("Entry", &vec![0; LIMIT + 1], &[]).is_err());
    let mut r = Reader::new(&[0, 0, 0xff, 0x7f]);
    assert!(r.string(0x7fff0000).is_err());
}
#[test]
fn fixture_project_has_a_real_compound_file_designer() {
    let bytes = native_fixture::project(false).unwrap();
    assert!(crate::ovba::Project::read(&bytes).unwrap().module("Entry").is_some());
}

#[test]
fn source_edits_preserve_baseclass_and_all_original_designer_streams() {
    use std::io::{Cursor, Read};
    let original = native_fixture::project(false).unwrap();
    let mut p = crate::ovba::Project::read(&original).unwrap();
    assert_eq!(p.form_designers().unwrap()["forms"][0]["name"], "Entry");
    p.set_module("Module1", "Sub OpenEntry()\n Entry.Show vbModeless\nEnd Sub\nSub Another()\nEnd Sub").unwrap();
    let saved = p.write().unwrap();
    let mut before = cfb::CompoundFile::open(Cursor::new(original)).unwrap();
    let mut after = cfb::CompoundFile::open(Cursor::new(saved.clone())).unwrap();
    for stream in ["/Entry/f", "/Entry/o"] {
        let mut a = Vec::new();
        let mut b = Vec::new();
        before.open_stream(stream).unwrap().read_to_end(&mut a).unwrap();
        after.open_stream(stream).unwrap().read_to_end(&mut b).unwrap();
        assert_eq!(a, b);
    }
    let mut project = String::new();
    after.open_stream("/PROJECT").unwrap().read_to_string(&mut project).unwrap();
    assert!(project.contains("BaseClass=Entry\r\n"));
    assert_eq!(crate::ovba::Project::read(&saved).unwrap().form_designers().unwrap()["forms"].as_array().unwrap().len(), 1);
}

#[test]
fn unsupported_controls_have_a_per_form_diagnostic() {
    let bytes = native_fixture::project(true).unwrap();
    let report = crate::ovba::Project::read(&bytes).unwrap().form_designers().unwrap();
    assert_eq!(report["forms"], json!([]));
    assert!(report["unsupported"][0]["reason"].as_str().unwrap().contains("27"));
}
#[test]
fn compressed_strings_expand_unicode_instead_of_using_the_project_codepage() {
    assert_eq!(Reader::new(&[0xe9, 0, 0, 0]).string(0x80000001).unwrap(), "é");
    assert!(Reader::new(&[0x00, 0xd8, 0, 0]).string(2).is_err());
    assert!(Reader::new(&[0, 0, 0, 0]).string(3).is_err());
}

#[test]
fn mandatory_drawbuffer_is_range_checked() {
    let (mut f, o) = native_fixture::streams(false);
    f[16..20].copy_from_slice(&0u32.to_le_bytes());
    assert!(parse("Entry", &f, &o).unwrap_err().contains("DrawBuffer"));
}

#[path = "../../examples/support/containers.rs"]
mod nested;

#[test]
fn binary_container_storage_order_and_page_ids() {
    let streams = nested::streams();
    let f = super::parse_storage(nested::NAME, &streams, "").unwrap();
    let rows = f["controls"].as_array().unwrap();
    assert_eq!(
        rows.iter().map(|c| c["name"].as_str().unwrap()).collect::<Vec<_>>(),
        ["Group", "Amount", "Save", "Tabs", "Summary", "Confirm", "Products", "Add"]
    );
    assert_eq!(rows[1]["parent"], "Group");
    assert_eq!(rows[4]["parent"], "Tabs");
    assert_eq!(rows[5]["parent"], "Summary");
    assert_eq!(rows[3]["value"], 0);
    assert_eq!(rows[4]["caption"], "Summary");
}
#[test]
fn binary_container_truncations_duplicates_and_missing_streams_fail() {
    let streams = nested::streams();
    for (index, (_, bytes)) in streams.iter().enumerate() {
        for cut in 0..bytes.len() {
            let mut broken = streams.clone();
            broken[index].1.truncate(cut);
            assert!(super::parse_storage(nested::NAME, &broken, "").is_err(), "stream {index}, cut {cut}");
        }
    }
    for index in 0..streams.len() {
        if streams[index].0 == "/o" {
            continue;
        }
        let mut broken = streams.clone();
        broken.remove(index);
        assert!(super::parse_storage(nested::NAME, &broken, "").is_err());
    }
    let mut duplicate = streams.clone();
    duplicate.push(streams[0].clone());
    assert!(super::parse_storage(nested::NAME, &duplicate, "").is_err());
    let mut broken = streams.clone();
    let x = broken.iter_mut().find(|(p, _)| p == "/i02/x").unwrap();
    let len = x.1.len();
    x.1[len - 4..].copy_from_slice(&4u32.to_le_bytes());
    assert!(super::parse_storage(nested::NAME, &broken, "").is_err());
}
#[test]
fn explicit_frm_frx_import_is_atomic_and_preserves_nested_streams() {
    use crate::ovba::form_import::ImportedForm;
    for (prefix, offset) in [(0, 0), (24, 0), (64, 16)] {
        let frm = nested::frm(offset);
        let frx = nested::frx(prefix, offset).unwrap();
        let form = ImportedForm::read(&frm, &frx).unwrap();
        let mut p = crate::ovba::Project::new();
        form.install(&mut p).unwrap();
        let bytes = p.write().unwrap();
        let mut after = crate::ovba::Project::read(&bytes).unwrap();
        assert_eq!(after.form_designers().unwrap()["forms"][0]["controls"].as_array().unwrap().len(), 8);
        after.set_module("Extra", "Sub Hello()\nEnd Sub").unwrap();
        let saved = after.write().unwrap();
        let mut cf = cfb::CompoundFile::open(std::io::Cursor::new(saved)).unwrap();
        for (path, expected) in nested::streams() {
            let mut got = Vec::new();
            std::io::Read::read_to_end(&mut cf.open_stream(format!("/{}{path}", nested::NAME)).unwrap(), &mut got).unwrap();
            assert_eq!(got, expected);
        }
        let before = p.modules.clone();
        assert!(ImportedForm::read(&frm, &frx).unwrap().install(&mut p).is_err());
        assert_eq!(before, p.modules);
    }
}
#[test]
fn frm_frx_rejects_paths_names_offsets_corruption_and_excessive_prefixes() {
    use crate::ovba::form_import::ImportedForm;
    let frm = nested::frm(0);
    let frx = nested::frx(24, 0).unwrap();
    for bad in [
        frm.replace("NativeContainer.frx", "../NativeContainer.frx"),
        frm.replace(":0000", ":FFFFFF"),
        frm.replace("Attribute VB_Name = \"NativeContainer\"", "Attribute VB_Name = \"Other\""),
        frm.replace("End\nAttribute", "Attribute"),
        frm.replace("OleObjectBlob", "OtherProperty"),
    ] {
        assert!(ImportedForm::read(&bad, &frx).is_err(), "{bad}");
    }
    assert!(ImportedForm::read(&frm, &nested::frx(65, 0).unwrap()).is_err());
    for cut in [0, 23, 32, 1024, frx.len() / 2] {
        assert!(ImportedForm::read(&frm, &frx[..cut]).is_err());
    }
}

#[test]
fn tab_array_character_counts_cannot_overwrite_the_compression_flag() {
    // Exercise through the same array reader used by MultiPage, including UTF-16.
    let mut bytes = 6u32.to_le_bytes().to_vec();
    bytes.extend("Página".encode_utf16().flat_map(u16::to_le_bytes));
    assert_eq!(super::containers::strings(&mut Reader::new(&bytes), bytes.len()).unwrap(), ["Página"]);
    for count in [0x40000000u32, 0x7fffffff, 65537, 0x80010001] {
        assert!(super::containers::strings(&mut Reader::new(&count.to_le_bytes()), 4).is_err());
    }
}

#[test]
fn binary_multipage_boolean_flags_and_internal_unnamed_tabs() {
    let mut streams = nested::streams();
    let x = &mut streams.iter_mut().find(|(p, _)| p == "/i02/x").unwrap().1;
    // Three 8-byte PageProperties, then the MultiPage header and property mask.
    x[28] |= 1 << 3; // non-default Flags is FALSE, without a scalar DataBlock field.
    let form = super::parse_storage(nested::NAME, &streams, "").unwrap();
    assert_eq!(form["controls"][3]["enabled"], false);
    let bytes = native_fixture::site("", 0, 18, 8, 0, 0);
    assert!(site(&mut Reader::new(&bytes)).is_ok());
    let bytes = native_fixture::site("", 0, 17, 8, 0, 0);
    assert!(site(&mut Reader::new(&bytes)).is_err());
}
