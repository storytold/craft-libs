//! CC0 raw.pixls.us captures with independently registered companion DNGs.
//! See docs/headerless.md for the measurement method and additional negatives.
use craft_raw::{Orientation, RawData, RawFormat, Rect, decode, probe_info};
use sha2::{Digest, Sha256};

#[test]
#[ignore = "requires CRAFT_RAW_CHDK_DIR with files named by numeric ID"]
fn paired_chdk_captures() {
    let dir = std::path::PathBuf::from(std::env::var_os("CRAFT_RAW_CHDK_DIR").unwrap());
    for (id, reference, hash) in [
        ("747", "748", "3477b7eb60e51526959cf4d38c134d10b8c02f07d5111762681c22b42f5005ae"),
        ("1267", "1268", "30c28c93443e24c1d41f7019eb17c80e6468538aa75e7e3f19aad049ba0b8ff7"),
        ("1269", "1270", "3aef4df3594e9d2dc9feb37421bd378087947410fae3bf797855d6c060b200e9"),
        ("1271", "1272", "39690faec1d3fbbd05b94c957d5c7ac96c6d2f93e2963a0e6b4516d9dba6d8b3"),
        ("1273", "1276", "e41141ae84ed3e7d2f05735170d7c00612785daffe376897a3dee2eb435bea86"),
        ("1274", "1275", "cc0b46617e8f2af2513297dde65665c51f017ed67463333b65fe6c21ab7f8a96"),
        ("1981", "1980", "24ad7906d892085ce467740ff5a311cd4953793b2332bba1e3300bd98c314ab2"),
        ("2026", "2025", "829294ffe841543783e8a71b0a875ffbcc0932378f72dec0deeb07827b6b19cf"),
        ("2390", "2389", "399e4c2538f45703619d4280d8fcc8ed7933ccea9b78dc52b9cc506c68cb1192"),
        ("2813", "2814", "7d6bf9726cf460eb9573896b0d7f89a2c2a6360bcda0afe083f6364e4b9b95ed"),
        ("2924", "2923", "908a7006c9939dd9ced54333a78fa11c134cf3fc46949c9fc6834690809e9eb7"),
        ("2926", "2925", "f663a36689f457d10476d45f4a8d1e3dea67899ca2b7d99ca7047d7e4cea1839"),
        ("3295", "3296", "8f8bd2a85f04688c4ada3959c19d31d0afd0fd40aa0a88013ba7be74be2b6644"),
        ("6985", "6984", "cb591fde11fa6917cc579397fb6c725ad7b7bccfcbbc7ea28f983e1b62a5f6f9"),
    ] {
        let dng = probe_info(&std::fs::read(dir.join(reference)).unwrap()).unwrap();
        let src = std::fs::read(dir.join(id)).unwrap();
        let info = probe_info(&src).unwrap();
        let image = decode(&src).unwrap();
        assert_eq!(dng.format, RawFormat::Dng);
        assert_eq!(info.format, RawFormat::Headerless);
        assert_eq!((info.width, info.height, info.bits), (dng.width, dng.height, dng.bits));
        assert_eq!(info.orientation, Orientation::Normal);
        assert_eq!(info.orientation, dng.orientation);
        assert_eq!(info.cfa.unwrap().name(), dng.cfa.unwrap().name());
        let a = info.active_area;
        let b = dng.active_area;
        assert_eq!(a, image.active_area);
        // Compare the complete rectangle, including the edges a second
        // reference excludes on shared sensor layouts.
        let other = match id {
            "2390" => "2918",
            "2813" => "905",
            "747" => "2025",
            "2026" => "748",
            "1269" => "1276",
            "1273" => "1270",
            _ => reference,
        };
        let c = probe_info(&std::fs::read(dir.join(other)).unwrap()).unwrap().active_area;
        let x = b.x.max(c.x);
        let y = b.y.max(c.y);
        assert_eq!(a, Rect::new(x, y, (b.x + b.width).min(c.x + c.width) - x, (b.y + b.height).min(c.y + c.height) - y), "{id}");
        let reference = decode(&std::fs::read(dir.join(reference)).unwrap()).unwrap();
        assert_eq!(image.black.mean(), reference.black.mean());
        assert_eq!(image.white[0], reference.white[0]);
        let RawData::U16(data) = image.data else { panic!() };
        let mut sha = Sha256::new();
        for row in data.chunks_exact(info.width) {
            sha.update(row.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
        }
        assert_eq!(format!("{:x}", sha.finalize()), hash, "{id}");
    }
}
