//! Local raw.pixls.us CC0 files named by numeric ID. Hashes cover the entire
//! sensor buffer (including borders), little-endian u16 after expansion.
use craft_raw::{Limits, RawData, RawFormat, decode, decode_with, probe_info};
use sha2::{Digest, Sha256};

#[test]
#[ignore = "requires CRAFT_RAW_KODAK_DIR"]
fn kodak_cc0() {
    let dir = std::path::PathBuf::from(std::env::var_os("CRAFT_RAW_KODAK_DIR").unwrap());
    for (id, w, h, hash) in [
        ("1347", 3040, 2016, "ebf9adb8df2bb8b813bf33cd7f3ca3951290abeb89be20a531947cae89257893"),
        ("2319", 4516, 3012, "a801a9e0528b965af26e1cb938042c20b2695e8c8801a09fbb35c44dbc820a59"),
        ("2338", 848, 976, "89554a870ffd8f2d0b742805c68688ed8eaf7ec7c121aabcc5a8f81c4ed07eb4"),
        ("2339", 3280, 2454, "dfab9d395ccaea4bbdeba11c5c4b750fb78c8d6ecfb1952d2ef664a3f26bae30"),
        ("2345", 3088, 2310, "5b6e01f3254ae13426fb8d7c74e1fabdc71dd3cc66b67d90d1e01e70e8136a44"),
        ("2573", 1736, 1160, "8f66425276edb479f8f9f4b98c5e5849332752c0b20688c26ec3322e208a6152"),
        ("2635", 4516, 3012, "0fd72dc47cddff35514f7ec5a0b93b9475d97d6a2e66c5d41c0dfdcb00895331"),
        ("2969", 4016, 3008, "c1dc0bc6ab3901c1a41945c21108aba847016d44a3320cb53261683c0f726d40"),
        ("2970", 4516, 3012, "64f29b1905dfd2af62d5c31110b6f44e6fdabbca267993d8426de4f98a5ebd59"),
        ("3482", 4304, 3222, "5e96ff8797b32b689e86d6b7545046b41d2b1fbfc85981293466bff7ade4bb09"),
        ("5138", 4516, 3012, "32c83d767b8693053e489d31bec3980bb34dd0888e7d36dc45352578632ce4eb"),
    ] {
        let bytes = std::fs::read(dir.join(id)).unwrap();
        let info = probe_info(&bytes).unwrap();
        assert_eq!((info.format, info.width, info.height), (RawFormat::KodakDcs, w, h));
        let mut limits = Limits::default();
        limits.max_samples = w * h - 1;
        assert!(decode_with(&bytes, &limits).is_err());
        let im = decode(&bytes).unwrap();
        im.validate().unwrap();
        assert_eq!(im.crop, info.crop);
        assert_eq!(im.crop, im.crop.clipped(w, h));
        assert_eq!(im.wb_multipliers, info.wb_multipliers);
        assert!(info.wb_multipliers.unwrap().iter().all(|x| (0.5..3.).contains(x)));
        assert!(im.black.mean() < im.white[0]);
        if id != "2573" {
            assert!(info.color.color_matrix[0].is_some(), "{id}");
            // Balanced RGB white must map to D50.
            for (row, target) in info.color.forward_matrix[0].unwrap().iter().zip([0.9642, 1., 0.8251]) {
                assert!((row.iter().sum::<f64>() - target).abs() < 0.001, "{id}");
            }
            if id == "2339" {
                // X of the balanced red primary: ROMM RGB to XYZ D50
                // applied to the first column of 0xfb01 (signed Q16.16).
                let x = (0.797675 * 50220. + 0.135192 * 5693. + 0.031353 * 3389.) / 65536.;
                assert!((info.color.forward_matrix[0].unwrap()[0][0] - x).abs() < 0.0001);
            }
            let expected = match id {
                "1347" => (3032, 2008),
                "2338" => (820, 615),
                "2339" => (3264, 2448),
                "2345" => (3072, 2304),
                "2969" => (4000, 3000),
                "3482" => (4288, 3216),
                _ => (4500, 3000),
            };
            assert_eq!(info.developed_size(), expected);
            let cfa = if matches!(id, "2339" | "2345" | "2969") { "BGGR" } else { "GRBG" };
            assert_eq!(info.cfa.as_ref().unwrap().name(), cfa);
        }
        let RawData::U16(data) = im.data else { panic!() };
        assert_eq!(data.len(), w * h);
        let mut digest = Sha256::new();
        for row in data.chunks_exact(w) {
            digest.update(row.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
        }
        assert_eq!(format!("{:x}", digest.finalize()), hash, "{id}");
    }
}
