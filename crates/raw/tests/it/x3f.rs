//! CC0 raw.pixls.us ids and regression digests of interleaved LE16 samples.
//! Set CRAFT_RAW_X3F_DIR to a directory containing files named by numeric id.
use craft_raw::{Limits, RawData, decode, probe_info, x3f::decode_native};
use sha2::{Digest, Sha256};

const FILES: &[(&str, &str)] = &[
    ("1111", "72715111795aa235914b7e13ae364c4035b6a202c4e4e7c6e55a1286a6a0fd94"),
    ("1116", "8cfbb29b663d0342c30e2fa56f578d223bbae175a050d3c8cd75f03ffa4c8c5a"),
    ("1211", "8e223737b3a31717404961bd47a6b86f7eda995a58e3064cecccee9e51436126"),
    ("1863", "086e8cd5377a6bd95888cea49585b4724541c98ab38522b8795e8121b4b1e14e"),
    ("2494", "4caafed0d1f78a594c4785148a6bc7ce732176ad182a7219efcca5f50e70e178"),
    ("3499", "2ad2068e59926c7e190d5365805a3ea432879778a6444987268ed8425815e88b"),
    ("4462", "81780d5b52c8eba83f2a7d741ab48aa274e5b9543ebff17275cc7b61ffa14c65"),
    ("4918", "c6547387c357f478f12d1a28034d089884b57a4f24eddee32b3dea13f6079869"),
    ("5540", "78cdfc2dd27fd637faa74a26401e9ebef9308b6166ed674887e5f4a317283822"),
    ("5759", "3ac12f3e65ecd807902f835e3fa63081b85abd6a40d9cc4e680f08a6a86e1391"),
    ("6756", "38e8ab5bcf4fa178098551c5fab0e51b4319a55963dc159c9bf9273998423e5d"),
    ("853", "4fb5b42ec6ed636cd53df0d187ad9e0a3b03c9461695d0d577b47ad3c7dd38fd"),
    ("855", "f4164d231603fe19dc13d41ea81659e34151649d7906938fc769c2f358381e3b"),
    ("894", "bfbe61bb478e41a51bac95f979b2c0c431d0bb39c2c50049ac369b89e1040e57"),
];

#[test]
#[ignore = "requires local CC0 X3F files"]
fn x3f_cc0() {
    let dir = std::path::PathBuf::from(std::env::var_os("CRAFT_RAW_X3F_DIR").unwrap());
    for &(id, expected) in FILES {
        let b = std::fs::read(dir.join(id)).unwrap();
        let info = probe_info(&b).unwrap();
        assert_eq!(info.cpp, 3);
        assert!(info.cfa.is_none() && info.camera.model.is_some());
        let mut limit = Limits::default();
        limit.max_samples = info.width * info.height * 3 - 1;
        assert!(decode_native(&b, &limit).is_err());
        limit.max_samples += 1;
        let raw = decode_native(&b, &limit).unwrap();
        assert_eq!(raw.info, info);
        assert_eq!(raw.correction.is_some(), id != "4462");
        assert_eq!(info.wb_multipliers.is_some(), id != "4462");
        if id == "4462" {
            assert_eq!(raw.preset.as_deref(), Some("Sunlight"));
        }
        for p in &raw.planes {
            assert_eq!(p.samples.len(), p.width * p.height);
        }
        if id == "1111" {
            assert_eq!((info.crop.x, info.crop.width, raw.planes[2].width), (304, 4816, 6272));
        }
        drop(raw);
        let image = decode(&b).unwrap();
        let RawData::U16(data) = image.data else { panic!("expected integer layers") };
        let mut hash = Sha256::new();
        for chunk in data.chunks(4096) {
            hash.update(chunk.iter().flat_map(|n| n.to_le_bytes()).collect::<Vec<_>>());
        }
        assert_eq!(format!("{:x}", hash.finalize()), expected, "{id}");
    }
}
