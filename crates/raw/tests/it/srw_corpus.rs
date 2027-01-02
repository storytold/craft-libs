//! External CC0 samples from raw.pixls.us, fetched by ID and verified against
//! the repository's published checksums. Set CRAFT_RAW_SRW_DIR to a directory
//! of <id>.srw files. Only hashes of the little-endian u16 mosaics are kept.
//! The first twelve come from the pre-compression reader. The rest pin the
//! measured decodes after comparing Bayer channels with the embedded JPEG.
use craft_raw::{RawData, RawFormat, Rect, decode, probe_info};
use craft_tiff::{Tiff, tags as t};
use sha2::{Digest, Sha256};

#[test]
fn samsung_sensor_buffers() {
    let Some(dir) = std::env::var_os("CRAFT_RAW_SRW_DIR") else {
        eprintln!("SKIPPED: set CRAFT_RAW_SRW_DIR to the folder of the <id>.srw files");
        return;
    };
    for (id, w, h, bits, expected) in [
        (1204, 3688, 2780, 14, "35788e589a45036d733a6df4790b087bab6fee6e9d40285995c9a828a7e65b5c"),
        (1831, 5632, 3720, 12, "3b750eef6acdeada844e42785479b89022dc1b5862de05eb0a1488f6cf626174"),
        (2588, 5632, 3720, 12, "f8d04451eade7136fb51af4b5a612f8bd39a2d1b28fccad4e7dfc8dc45989bc6"),
        (4262, 3728, 2781, 12, "69ef32c3c99871e7810bec4d68f083f195af22dd4a53b7ceb205fb2d3684dbc2"),
        (4422, 5632, 3720, 12, "ea092f06e8fdb3fe6aae06db0a1257137dbe6a770ac252e71f06fe9b79e7643a"),
        (4423, 5632, 3720, 12, "d1d866e5a26e73ac3912438f0154aff0390da2d1597b11d80ba591ca254881ed"),
        (4424, 5632, 3720, 12, "9c06534382b3361bb36b740a3c227cad3d5b837b95c7416cb9506e4b17600d35"),
        (5370, 5632, 3720, 12, "bf1ad3e8db7780f7f72e744850935bf04379b406a5e78c8e432213f9f2f19353"),
        (5684, 4704, 3124, 12, "d26dff7ebc68b3c768e8f7ca03c97eb35000ac8a4bbbb0d15c59406a70c2a299"),
        (5913, 4704, 3124, 12, "61edd77dde3f61816e6fda6b7cb4051a1cf60562bf7b84365c335876451c7550"),
        (5985, 4704, 3124, 12, "786d2ce4d74af1366db83b47552e0e2a5d9a9282521702ec9a664e81026441bd"),
        (839, 5632, 3720, 12, "cd632e12159cb25384bcb4217ca222db8871052fe521788099b09639cf3ce200"),
        (881, 5546, 3714, 12, "ee1ff23879966f71fc075d2db551aa4ebc7dc10482ca2ea3da5731c5cff76b3f"),
        (1832, 5546, 3714, 12, "171030c9e3939deb3b991d1abb0e0d44047a03ce5d9fe99688ee4fd24539edbb"),
        (5365, 5536, 3714, 12, "213f35a512ad57376b260c058455adeb17cad6c1dde44a977d3393390ee8679a"),
        (6880, 5546, 3714, 12, "48846b43a1c84610c3e71e4b4516d5857b28506849989d8d67c3313b6f7542be"),
        (1190, 5600, 3714, 12, "314b57f905795bd9d16017f5d55ab8bbf904fff989167aa01a35d62ebef8d714"),
        (3765, 5664, 3710, 12, "2de3b3b235ed14f869e52d110316311a27120b2bc22ac123eb669ad64cc6df79"),
        (6854, 5600, 3714, 12, "eddc4370384a183badc9d0a1a6b02105cb48aff25cc685e6d39ef71c8b022b46"),
        (3668, 6496, 4336, 12, "216b1e8ef31db4060c05963640201746a1d7fa4971c2fab229dcdd43007866ae"),
        (3669, 6496, 4336, 12, "03ae5b4254526f364df5307a235eaa44d3a0d208402f80dc689b65d7ed5e296b"),
        (3670, 6496, 4336, 14, "c8951724d63c286235e663a041919fefad808f53e07e309d55ea052ff6eee9aa"),
        (3671, 6496, 4336, 14, "530ecc64068094f208e476b04bcdd8ecc9d5f0a45e21fd76c0ae600676898d78"),
        (837, 6496, 4336, 14, "9e5281dfcd34c3adb8a2628509de622209471f1d765328c286758b97c93955c1"),
    ] {
        let bytes = std::fs::read(std::path::Path::new(&dir).join(format!("{id}.srw"))).unwrap();
        let header = probe_info(&bytes).unwrap();
        let raw = decode(&bytes).unwrap();
        raw.validate().unwrap();
        assert_eq!((raw.format, raw.width, raw.height, raw.cpp, raw.bits), (RawFormat::Srw, w, h, 1, bits), "{id}");
        assert_eq!(header.cfa, raw.cfa, "{id}");
        assert_eq!(header.active_area, raw.active_area, "{id}");
        assert_eq!(header.crop, raw.crop, "{id}");
        // A sensor hash alone cannot catch a misplaced frame or a phase
        // error. Compare the picture in stored coordinates, before rotation.
        let tiff = Tiff::parse(&bytes).unwrap();
        let exif = tiff.exif().unwrap();
        assert_eq!(raw.crop.width, exif.u32(t::PIXEL_X_DIMENSION).unwrap() as usize, "{id}");
        assert_eq!(raw.crop.height, exif.u32(t::PIXEL_Y_DIMENSION).unwrap() as usize, "{id}");
        let x = raw.active_area.x + raw.crop.x;
        let y = raw.active_area.y + raw.crop.y;
        let phase = raw.cfa.as_ref().unwrap().shifted(x, y).name();
        // The measured origins and the distinction between the stored
        // and cropped patterns are documented in docs/srw-geometry.md.
        let expected_frame = match id {
            1204 => (16, 16, "RGGB"),
            4262 => {
                assert_eq!(raw.active_area, Rect::new(36, 22, 3648, 2736));
                (36, 366, "RGGB")
            }
            5684 | 5913 | 5985 => (21, 14, "GBRG"),
            839 | 1831 | 2588 | 4422..=4424 | 5370 => (78, 16, "GRBG"),
            1190 | 6854 => (96, 42, "GRBG"),
            3765 => (132, 40, "RGGB"),
            837 | 3668..=3671 => (0, 0, "GRBG"),
            881 | 1832 | 5365 | 6880 => (48, 28, "GRBG"),
            _ => panic!("missing SRW framing evidence for {id}"),
        };
        assert_eq!((x, y, phase.as_str()), expected_frame, "{id}");
        match id {
            // The V1 SensorAreas rectangle is in a wider coordinate system.
            881 | 1832 | 5365 | 6880 => {
                assert_eq!((raw.crop.width, raw.crop.height), (5472, 3648), "{id}");
                // Centre registration against the camera JPEG, in raw pixels.
                let (x, y) = match id {
                    881 => (54, 31),
                    1832 => (52, 29),
                    5365 => (40, 25),
                    _ => (42, 25),
                };
                assert!(raw.active_area.x.abs_diff(x) <= 8 && raw.active_area.y.abs_diff(y) <= 4, "{id}");
            }
            1190 | 6854 => assert_eq!(raw.cfa.as_ref().unwrap().name(), "GRBG"),
            3765 => assert_eq!(raw.cfa.as_ref().unwrap().name(), "RGGB"),
            _ => {}
        }
        assert!(raw.black.mean() >= 0.0 && raw.black.mean() < raw.white[0] / 10.0, "{id}");
        assert!(raw.white[0] > (1u32 << (bits - 1)) as f32 && raw.white[0] < (1u32 << bits) as f32, "{id}");
        let RawData::U16(p) = raw.data else { panic!("integer SRW {id}") };
        assert_eq!(p.len(), w * h);
        let mut hash = Sha256::new();
        let mut buf = [0u8; 8192];
        for chunk in p.chunks(buf.len() / 2) {
            for (v, dst) in chunk.iter().zip(buf.as_chunks_mut::<2>().0.iter_mut()) {
                dst.copy_from_slice(&v.to_le_bytes());
            }
            hash.update(&buf[..chunk.len() * 2]);
        }
        assert_eq!(format!("{:x}", hash.finalize()), expected, "{id}");
    }
}
