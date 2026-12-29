//! Original numerical products, with metadata deliberately resembling image fields.

use craft_image_codecs::{CodecError, Limits, pds3::decode};

fn product(kind: &str, edits: &[(&str, &str)]) -> Vec<u8> {
    let mut label = format!(
        "PDS_VERSION_ID = PDS3\nRECORD_TYPE = FIXED_LENGTH\nRECORD_BYTES = 4\nFILE_RECORDS = 131\n\
         LABEL_RECORDS = 128\n^IMAGE_HEADER = 129\n^IMAGE = 130\n\
         /* LINES = 9 */\nGROUP = REQUEST\nLINES = 17\nNOTE =\n\"request\nEND\nLINES = 6\"\nEND_GROUP = REQUEST\n\
         OBJECT = IMAGE_HEADER\nBYTES = 4\nEND_OBJECT = IMAGE_HEADER\n\
         OBJECT = IMAGE\nLINES = 2\nLINE_SAMPLES = 2\nSAMPLE_TYPE = {kind}\nSAMPLE_BITS = 16\n\
         SAMPLE_BIT_MASK = 2#0000111111111111#\nEND_OBJECT = IMAGE\nEND\n"
    );
    for &(from, to) in edits {
        assert!(label.contains(from));
        label = label.replace(from, to);
    }
    assert!(label.len() <= 512);
    let mut bytes = label.into_bytes();
    bytes.resize(512, b' ');
    bytes.extend_from_slice(b"HEAD");
    bytes.extend_from_slice(&[0xff, 0xfe, 0, 1, 0x0a, 0x20, 0x80, 0]);
    bytes
}

#[test]
fn follows_the_pointer_and_keeps_signed_counts_including_high_bits() {
    for pointer in ["130", "517 <BYTES>"] {
        let b = product("MSB_INTEGER", &[("130", pointer)]);
        let image = decode(&b, Limits::default()).unwrap();
        assert_eq!(image.header, b"HEAD");
        assert!(image.label.ends_with("\nEND\n"));
        assert_eq!(image.sample_bit_mask, Some(4095));
        assert_eq!(image.samples().collect::<Vec<_>>(), [-2, 1, 2592, -32768].map(f64::from));
    }
}

#[test]
fn distinguishes_sign_and_byte_order() {
    for (kind, values) in [
        ("LSB_INTEGER", [-257, 256, 8202, 128]),
        ("MSB_UNSIGNED_INTEGER", [65534, 1, 2592, 32768]),
        ("LSB_UNSIGNED_INTEGER", [65279, 256, 8202, 128]),
    ] {
        let b = product(kind, &[]);
        assert_eq!(decode(&b, Limits::default()).unwrap().samples().collect::<Vec<_>>(), values.map(f64::from));
    }
}

#[test]
fn bare_byte_rows_keep_whitespace_and_zeroes() {
    let mut b = product(
        "UNSIGNED_INTEGER",
        &[
            ("^IMAGE_HEADER = 129\n", ""),
            ("130", "129"),
            ("131", "130"),
            ("OBJECT = IMAGE_HEADER\nBYTES = 4\nEND_OBJECT = IMAGE_HEADER\n", ""),
            ("LINE_SAMPLES = 2", "LINE_SAMPLES = 4"),
            ("BITS = 16", "BITS = 8"),
            ("0000111111111111", "11111111"),
        ],
    );
    b.drain(512..516);
    b[512] = b' ';
    let image = decode(&b, Limits::new(4, 2, 8, 8)).unwrap();
    assert_eq!(image.raster(), &b[512..]);
    assert!(image.samples().eq(b[512..].iter().copied().map(f64::from)));
}

#[test]
fn rejects_overlaps_truncation_and_bad_record_counts() {
    let b = product("MSB_INTEGER", &[]);
    for end in 0..b.len() {
        assert!(decode(&b[..end], Limits::none()).is_err());
    }
    for edit in [
        ("130", "0"),
        ("130", "129"),
        ("130", "516 <BYTES>"),
        ("130", "18446744073709551615"),
        ("129", "128"),
        ("131", "132"),
        ("128", "3"),
        ("BYTES = 4\nEND", "BYTES = 8\nEND"),
        ("RECORD_BYTES = 4", "RECORD_BYTES = 4294967295"),
        ("LINES = 2", "LINES = 4294967295"),
        ("LINE_SAMPLES = 2", "LINE_SAMPLES = 0"),
    ] {
        assert!(decode(&product("MSB_INTEGER", &[edit]), Limits::none()).is_err(), "{edit:?}");
    }
}

#[test]
fn accepts_default_directions_only_as_a_pair() {
    let pair = "LINES = 2\nLINE_DISPLAY_DIRECTION = DOWN\nSAMPLE_DISPLAY_DIRECTION = RIGHT";
    let b = product("MSB_INTEGER", &[("LINES = 2", pair)]);
    assert!(decode(&b, Limits::default()).is_ok());
    for direction in ["LINE_DISPLAY_DIRECTION = DOWN", "SAMPLE_DISPLAY_DIRECTION = RIGHT"] {
        let b = product("MSB_INTEGER", &[("LINES = 2", &format!("LINES = 2\n{direction}"))]);
        assert!(decode(&b, Limits::default()).is_err());
    }
}

#[test]
fn rejects_ambiguous_labels_and_unsupported_encodings() {
    for edit in [
        ("PDS3", "PDS4"),
        ("130", "\"OTHER.IMG\""),
        ("130", "(\"X.IMG\", 130)"),
        ("LINES = 2", "LINES = 2\nLINES = 2"),
        ("END_GROUP = REQUEST", "END_GROUP = CAMERA"),
        ("END_OBJECT = IMAGE\n", ""),
        ("BITS = 16", "BITS = 12"),
        ("1111#", "111X#"),
        ("LINES = 2", "LINES = 2\nBANDS = 2"),
        ("LINES = 2", "LINES = 2\nLINE_PREFIX_BYTES = 2"),
        ("LINES = 2", "LINES = 2\nENCODING_TYPE = HUFFMAN"),
        ("LINES = 2", "LINES = 2\nLINE_DISPLAY_DIRECTION = UP"),
        ("MSB_INTEGER", "IEEE_REAL"),
        ("request", "request\""),
        ("^IMAGE = 130", "^IMAGE = 130\n^IMAGE = 130"),
    ] {
        assert!(decode(&product("MSB_INTEGER", &[edit]), Limits::default()).is_err(), "{edit:?}");
    }
}

#[test]
fn enforces_limits_even_on_borrowed_data() {
    let b = product("MSB_INTEGER", &[]);
    for limits in [Limits::new(2, 2, 4, 7), Limits::new(2, 2, 3, 8), Limits::new(1, 2, 4, 8)] {
        assert!(matches!(decode(&b, limits), Err(CodecError::LimitExceeded(_))));
    }
    craft_media_testkit::hostile::hammer("PDS3", &b, 10_000, |data| {
        let _ = decode(data, Limits::default());
    });
}

fn camera(header: &str) -> Vec<u8> {
    let mut b = product(
        "MSB_INTEGER",
        &[
            ("FILE_RECORDS = 131", "FILE_RECORDS = 194"),
            ("^IMAGE = 130", "^IMAGE = 193"),
            ("BYTES = 4\nEND", "BYTES = 256\nHEADER_TYPE = VICAR2\nEND"),
            ("\nOBJECT = IMAGE_HEADER", "\nPRODUCT_ID = \"ROCK\"\nOBJECT = IMAGE_HEADER"),
        ],
    );
    let mut bytes = header.as_bytes().to_vec();
    assert!(bytes.len() <= 256);
    bytes.resize(256, 0);
    b.splice(512..516, bytes);
    b
}

#[test]
fn cross_checks_the_embedded_camera_header_before_interpreting_words() {
    let h = "LBLSIZE=256 FORMAT='HALF' TYPE='IMAGE' RECSIZE=4 ORG='BSQ' NL=2 NS=2 NB=1 NBB=0 NLB=0 INTFMT='HIGH' BINTFMT='LOW' PROPERTY='IDENTIFICATION' NOTE='INTFMT=''LOW'' PRODUCT_ID=OTHER' PRODUCT_ID='ROCK'";
    let b = camera(h);
    assert_eq!(decode(&b, Limits::default()).unwrap().samples().next(), Some(-2.0));
    for (from, to) in [
        ("HIGH", "LOW"),
        ("HIGH", "UNKNOWN"),
        ("NS=2", "NS=1"),
        ("NL=2", "NL=4"),
        ("NB=1", "NB=2"),
        ("LBLSIZE=256", "LBLSIZE=128"),
        ("NBB=0", "NBB=1"),
        ("NLB=0", "NLB=2"),
        ("HALF", "BYTE"),
        ("RECSIZE=4", "RECSIZE=2"),
        ("ROCK", "SAND"),
        ("INTFMT='HIGH' ", ""),
        (" BINTFMT", " INTFMT"),
        ("LBLSIZE", "CORRUPT"),
        ("BSQ", "BIP"),
    ] {
        assert!(decode(&camera(&h.replace(from, to)), Limits::default()).is_err(), "{to}");
    }
    let mut other = b;
    let pos = other.windows(11).position(|b| b == b"MSB_INTEGER").unwrap();
    other[pos] = b'L';
    assert!(decode(&other, Limits::default()).is_err());
    let mut little = camera(&h.replace("HIGH", "LOW"));
    little[pos] = b'L';
    assert_eq!(decode(&little, Limits::default()).unwrap().samples().next(), Some(-257.0));
}

#[test]
fn detached_records_use_the_exact_companion_and_skip_prefixes() {
    use craft_image_codecs::pds3::{companion_name, decode_detached};
    use sha2::{Digest, Sha256};
    let label = "PDS_VERSION_ID = PDS3\nRECORD_TYPE = FIXED_LENGTH\nRECORD_BYTES = 4\nFILE_RECORDS = 2\n\
        ^IMAGE = (\"SKY.IMG\", 1)\nOBJECT = IMAGE\nLINES = 2\nLINE_SAMPLES = 2\nLINE_PREFIX_BYTES = 2\n\
        SAMPLE_BITS = 8\nSAMPLE_TYPE = UNSIGNED_INTEGER\nMISSING_CONSTANT = 0.0\nSCALING_FACTOR = 2\nOFFSET = -1\nEND_OBJECT = IMAGE\nEND\n";
    let data = [99, 100, 0, 1, 101, 102, 2, 3];
    let digest = Sha256::digest(data).into();
    let read = |s: &str, n: &str, b: &[u8]| decode_detached(s.as_bytes(), n, b, &digest, Limits::default()).map(|im| im.raster().to_vec());
    for pointer in ["\"SKY.IMG\" /* data */", "\"SKY.IMG\"", "(\"SKY.IMG\", 1)", "(\"SKY.IMG\", 1 <BYTES>)"] {
        let text = label.replace("(\"SKY.IMG\", 1)", pointer);
        let name = companion_name(text.as_bytes()).unwrap();
        assert_eq!(name, "SKY.IMG");
        let im = decode_detached(text.as_bytes(), name, &data, &digest, Limits::default()).unwrap();
        assert_eq!(im.raster(), &[0, 1, 2, 3]);
        assert_eq!(im.special_constants, [0.0]);
        assert_eq!(im.scaling_factor, 2.0);
        assert_eq!(im.value_offset, -1.0);
        assert!(decode(text.as_bytes(), Limits::default()).is_err());
    }
    for name in ["..", "../SKY.IMG", "A:SKY.IMG", "CON.IMG", "A\\B.IMG", "a.img:side", "Lpt1.img"] {
        assert!(companion_name(label.replace("SKY.IMG", name).as_bytes()).is_err());
    }
    assert!(read(label, "sky.img", &data).is_err());
    assert!(read(label, "SKY.IMG", &[5; 8]).is_err());
    for (from, to) in [
        (", 1)", ", 0)"),
        (", 1)", ", 2)"),
        ("= 2\nSAMPLE_BITS", "= 4\nSAMPLE_BITS"),
        ("0.0", "1.2"),
        ("0.0", "256"),
        ("UNSIGNED_INTEGER", "SUN_INTEGER"),
        ("OFFSET = -1", "OFFSET = inf"),
        ("END\n", "END\nX"),
    ] {
        assert!(read(&label.replace(from, to), "SKY.IMG", &data).is_err(), "{to}");
    }
    assert!(decode_detached(label.as_bytes(), "SKY.IMG", &data, &digest, Limits::new(2, 2, 4, 3)).is_err());
}

#[test]
fn checks_telemetry_and_row_prefixes_against_the_camera() {
    use craft_image_codecs::pds3::decode_detached;
    use sha2::{Digest, Sha256};
    let text = "PDS_VERSION_ID = PDS3\nRECORD_TYPE = FIXED_LENGTH\nRECORD_BYTES = 8\nFILE_RECORDS = 35\n\
        ^IMAGE_HEADER = (\"a.img\",1)\n^TELEMETRY_TABLE = (\"a.img\",33)\n^LINE_PREFIX_TABLE = (\"a.img\",34)\n^IMAGE = (\"a.img\",34)\n\
        PRODUCT_ID = \"A\"\nOBJECT = IMAGE_HEADER\nBYTES = 256\nHEADER_TYPE = VICAR2\nEND_OBJECT = IMAGE_HEADER\n\
        OBJECT = TELEMETRY_TABLE\nROWS = 1\nROW_BYTES = 8\nOBJECT = COLUMN\nBYTES = 8\nEND_OBJECT = COLUMN\nEND_OBJECT = TELEMETRY_TABLE\n\
        OBJECT = LINE_PREFIX_TABLE\nROWS = 2\nROW_BYTES = 4\nROW_SUFFIX_BYTES = 4\nEND_OBJECT = LINE_PREFIX_TABLE\n\
        OBJECT = IMAGE\nLINES = 2\nLINE_SAMPLES = 2\nLINE_PREFIX_BYTES = 4\nSAMPLE_BITS = 16\nSAMPLE_TYPE = SUN_INTEGER\nEND_OBJECT = IMAGE\nEND\n";
    let header = "LBLSIZE=256 FORMAT='HALF' TYPE='IMAGE' RECSIZE=8 ORG='BSQ' NL=2 NS=2 NB=1 NBB=4 NLB=1 INTFMT='HIGH' PROPERTY='IDENTIFICATION' PRODUCT_ID='A'";
    let read = |s: &str, h: &str| {
        let mut file = h.as_bytes().to_vec();
        file.resize(256, 0);
        file.extend_from_slice(b"12345678AAAA\xff\xff\0\x02BBBB\0\x03\0\x04");
        decode_detached(s.as_bytes(), "a.img", &file, &Sha256::digest(&file).into(), Limits::default()).map(|im| im.samples().collect::<Vec<_>>())
    };
    assert_eq!(read(text, header).unwrap(), [-1, 2, 3, 4].map(f64::from));
    let bytes = text.replace("LINE_SAMPLES = 2", "LINE_SAMPLES = 4").replace("BITS = 16", "BITS = 8");
    let byte_header = header.replace("HALF", "BYTE").replace("NS=2", "NS=4");
    assert_eq!(read(&bytes, &byte_header).unwrap(), [255, 255, 0, 2, 0, 3, 0, 4].map(f64::from));
    assert!(read(&bytes, header).is_err());
    for (from, to) in [("NBB=4", "NBB=0"), ("NLB=1", "NLB=0"), ("HIGH", "LOW"), ("ID='A'", "ID='B'")] {
        assert!(read(text, &header.replace(from, to)).is_err());
    }
    for (from, to) in [
        (",33)", ",32)"),
        ("ROWS = 2", "ROWS = 0"),
        ("ROW_SUFFIX_BYTES = 4", "ROW_SUFFIX_BYTES = 5"),
        ("ROW_BYTES = 4", "ROW_BYTES = 5"),
        ("a.img\",33", "b.img\",33"),
    ] {
        assert!(read(&text.replace(from, to), header).is_err());
    }
}

#[test]
fn sequential_planes_and_reversed_axes_keep_file_order() {
    let b = product(
        "MSB_INTEGER",
        &[
            ("LINES = 2", "LINES = 1\nBANDS = 2\nBAND_STORAGE_TYPE = BAND_SEQUENTIAL\nLINE_DISPLAY_DIRECTION = UP\nSAMPLE_DISPLAY_DIRECTION = LEFT"),
            ("\nGROUP = REQUEST\nLINES = 17\nNOTE =\n\"request\nEND\nLINES = 6\"\nEND_GROUP = REQUEST", ""),
        ],
    );
    let im = decode(&b, Limits::default()).unwrap();
    assert!(im.flip_vertical && im.flip_horizontal);
    assert_eq!((im.width, im.height, im.bands), (2, 1, 2));
    assert_eq!(im.samples().collect::<Vec<_>>(), [-2, 1, 2592, -32768].map(f64::from));
    assert!(decode(&b, Limits::new(2, 1, 2, 7)).is_err());
    let mut bad = b.clone();
    let start = bad.windows(9).position(|w| w == b"BANDS = 2").unwrap();
    bad[start + 8] = b'0';
    assert!(decode(&bad, Limits::none()).is_err());
}

#[test]
fn interleaved_lines_and_pixels_preserve_storage_order_and_skip_suffixes() {
    use craft_image_codecs::pds3::decode_detached;
    use sha2::{Digest, Sha256};
    let label = "PDS_VERSION_ID = PDS3\nRECORD_TYPE = FIXED_LENGTH\nRECORD_BYTES = 6\nFILE_RECORDS = 2\n^IMAGE = \"a.img\"\n\
        OBJECT = IMAGE\nLINES = 2\nLINE_SAMPLES = 2\nLINE_PREFIX_BYTES = 1\nLINE_SUFFIX_BYTES = 1\nBANDS = 2\n\
        BAND_STORAGE_TYPE = LINE_INTERLEAVED\nSAMPLE_BITS = 8\nSAMPLE_TYPE = UNSIGNED_INTEGER\nEND_OBJECT = IMAGE\nEND\n";
    let data = [90, 1, 2, 3, 4, 91, 92, 5, 6, 7, 8, 93];
    for mode in ["LINE_INTERLEAVED", "SAMPLE_INTERLEAVED"] {
        let text = label.replace("LINE_INTERLEAVED", mode);
        let im = decode_detached(text.as_bytes(), "a.img", &data, &Sha256::digest(data).into(), Limits::default()).unwrap();
        assert_eq!(im.raster(), [1, 2, 3, 4, 5, 6, 7, 8]);
        for bad in [text.replace("BYTES = 1", "BYTES = 2"), text.replace("BANDS = 2", "BANDS = 3"), text.replace(mode, "BAND_SEQUENTIAL")] {
            assert!(decode_detached(bad.as_bytes(), "a.img", &data, &Sha256::digest(data).into(), Limits::none()).is_err());
        }
    }
}

#[test]
fn detector_rows_cannot_become_image_samples() {
    use craft_image_codecs::pds3::{BandStorage, decode_detached};
    use sha2::{Digest, Sha256};
    let label = "PDS_VERSION_ID = PDS3\nOBJECT = FILE\nRECORD_TYPE = FIXED_LENGTH\nRECORD_BYTES = 8\nFILE_RECORDS = 3\n\
        ^IMAGE = \"a.img\"\n^ROWNUM_TABLE = (\"a.img\",3)\nOBJECT = IMAGE\nLINES = 1\nLINE_SAMPLES = 2\n\
        SAMPLE_TYPE = PC_REAL\nSAMPLE_BITS = 32\nBANDS = 2\nBAND_STORAGE_TYPE = LINE_INTERLEAVED\nMISSING_CONSTANT = -2.5\nEND_OBJECT = IMAGE\n\
        OBJECT = ROWNUM_TABLE\nROWS = 2\nROW_BYTES = 2\nEND_OBJECT = ROWNUM_TABLE\nEND_OBJECT = FILE\n\
        OBJECT = FILE\n^TRDR_HK_TABLE = \"other.tab\"\nOBJECT = TRDR_HK_TABLE\n^STRUCTURE = \"other.fmt\"\nEND_OBJECT = TRDR_HK_TABLE\nEND_OBJECT = FILE\nEND\n";
    let mut data = Vec::new();
    for x in [1.0f32, -2.5, 65535.0, f32::from_bits(0x7fc0_0123)] {
        data.extend(x.to_le_bytes());
    }
    data.extend([0, 42, 0, 96, 0, 0, 0, 0]);
    let read = |l: &str| {
        decode_detached(l.as_bytes(), "a.img", &data, &Sha256::digest(&data).into(), Limits::default()).map(|im| {
            assert_eq!(im.storage, BandStorage::LineInterleaved);
            assert_eq!(im.raster(), &data[..16]);
            assert_eq!(im.special_constants, [-2.5]);
            im.samples().collect::<Vec<_>>()
        })
    };
    let values = read(label).unwrap();
    assert_eq!(values[..3], [1.0, -2.5, 65535.0]);
    assert!(values[3].is_nan());
    for (from, to) in [
        (",3)", ",2)"),
        ("ROWS = 2", "ROWS = 1"),
        ("ROW_BYTES = 2", "ROW_BYTES = 4"),
        ("^TRDR_HK_TABLE", "^IMAGE"),
        ("END_OBJECT = FILE\nEND\n", "END\n"),
        ("a.img\",3", "b.img\",3"),
    ] {
        assert!(read(&label.replace(from, to)).is_err(), "{from}");
    }
}

fn voyager_raw() -> (&'static str, Vec<u8>) {
    let label = r#"PDS_VERSION_ID = PDS3
RECORD_TYPE = FIXED_LENGTH
RECORD_BYTES = 1024
FILE_RECORDS = 804
^VICAR_HEADER = ("C1234506_RAW.IMG",1)
^IMAGE = ("C1234506_RAW.IMG",2)
^VICAR_EXTENSION_HEADER = ("C1234506_RAW.IMG",804)
DATA_SET_ID = "VG1/VG2-S-ISS-2/3/4/6-PROCESSED-V1.0"
PRODUCT_ID = "C1234506_RAW.IMG.V1"
SOURCE_PRODUCT_ID = "C1234506.IMQ.V1"
PRODUCT_TYPE = DECOMPRESSED_RAW_IMAGE
SPACECRAFT_ID = VG1
IMAGE_NUMBER = 12345.06
OBJECT = VICAR_HEADER
HEADER_TYPE = VICAR
BYTES = 1024
RECORDS = 1
END_OBJECT = VICAR_HEADER
OBJECT = IMAGE
LINES = 800
LINE_SAMPLES = 800
LINE_PREFIX_BYTES = 224
SAMPLE_TYPE = UNSIGNED_INTEGER
SAMPLE_BITS = 8
SAMPLE_BIT_MASK = 11111111
END_OBJECT = IMAGE
OBJECT = VICAR_EXTENSION_HEADER
HEADER_TYPE = VICAR
BYTES = 1024
RECORDS = 1
END_OBJECT = VICAR_EXTENSION_HEADER
END
"#;
    let header=b"LBLSIZE=1024 FORMAT='BYTE' TYPE='IMAGE' EOL=1 RECSIZE=1024 ORG='BSQ' NL=800 NS=800 NB=1 NBB=224 NLB=2 TASK='TEST' LAB02='VGR-1   FDS 12345.06   ' ";
    let mut file = vec![0; 804 * 1024];
    file[..header.len()].copy_from_slice(header);
    file[803 * 1024..][..13].copy_from_slice(b"LBLSIZE=1024 ");
    for (i, row) in file[3072..803 * 1024].as_chunks_mut::<1024>().0.iter_mut().enumerate() {
        row[120..122].copy_from_slice(&((i + 1) as u16).to_le_bytes());
        row[220..224].copy_from_slice(&[1, 0, 32, 3]);
        row[224..].fill(i as u8);
    }
    (label, file)
}

#[test]
fn voyager_requires_consistent_camera_identifiers_and_all_line_numbers() {
    use craft_image_codecs::pds3::decode_detached;
    use sha2::{Digest, Sha256};
    let (label, mut file) = voyager_raw();
    let read = |l: &str, b: &[u8]| {
        decode_detached(l.as_bytes(), "C1234506_RAW.IMG", b, &Sha256::digest(b).into(), Limits::default()).map(|im| {
            assert_eq!(im.image_offset, 3072);
            assert_eq!(im.raster().len(), 640000);
            assert_eq!(im.raster()[639999], 31);
            assert_eq!(im.voyager_ranges.unwrap()[799], 0..800);
            im.declared_offset
        })
    };
    assert_eq!(read(label, &file).unwrap(), 1024);
    assert_eq!(read(&label.replace(",2)", ",4)"), &file).unwrap(), 3072);
    for (from, to) in [(",2)", ",3)"), ("12345.06", "12345.07"), ("VG1\n", "VG2\n"), (",804)", ",803)"), ("IMQ", "IMG"), ("804\n", "803\n")] {
        assert!(read(&label.replace(from, to), &file).is_err(), "{from}");
    }
    let nlb = file.windows(5).position(|b| b == b"NLB=2").unwrap() + 4;
    for i in [0, nlb, 802 * 1024 + 120, 803 * 1024, 3072 + 223] {
        file[i] ^= 8;
        assert!(read(label, &file).is_err());
        file[i] ^= 8;
    }
}

// An independent encoder for a synthetic image with two intensity levels.
// Encode suffixes too. Row counters exercise hundreds of different deltas.
fn compressed_exposure(first: u8, suffix: [u8; 4], line: u16) -> (Vec<u8>, usize, usize) {
    exposure_with_metadata(first, suffix, line, "NOTE = \"a note spanning\ntwo records\"")
}

fn exposure_with_metadata(first: u8, suffix: [u8; 4], line: u16, metadata: &str) -> (Vec<u8>, usize, usize) {
    let label = format!(
        "NJPL1I00PDS100000000 = SFDU_LABEL
RECORD_TYPE = VARIABLE_LENGTH
RECORD_BYTES = 836
SPACECRAFT_NAME = VOYAGER_2
{metadata}
OBJECT = IMAGE_HISTOGRAM
ITEMS = 256
ITEM_TYPE = VAX_INTEGER
ITEM_BITS = 32
END_OBJECT
OBJECT = ENCODING_HISTOGRAM
ITEMS = 511
ITEM_TYPE = VAX_INTEGER
ITEM_BITS = 32
END_OBJECT
OBJECT = ENGINEERING_TABLE
BYTES = 242
END_OBJECT
OBJECT = IMAGE
ENCODING_TYPE = HUFFMAN_FIRST_DIFFERENCE
LINES = 800
LINE_SAMPLES = 800
LINE_SUFFIX_BYTES = 36
SAMPLE_TYPE = UNSIGNED_INTEGER
SAMPLE_BITS = 8
SAMPLE_BIT_MASK = 2#11111111#
END_OBJECT
END"
    );
    let mut file = Vec::new();
    fn record(file: &mut Vec<u8>, bytes: &[u8]) {
        file.extend((bytes.len() as u16).to_le_bytes());
        file.extend(bytes);
        if bytes.len() % 2 == 1 {
            file.push(0);
        }
    }
    let n = label.lines().count() + 6;
    for (i, s) in label.lines().enumerate() {
        if i == 3 {
            for (k, rel) in [
                ("LABEL_RECORDS", 0),
                ("FILE_RECORDS", 806),
                ("^IMAGE_HISTOGRAM", 1),
                ("^ENCODING_HISTOGRAM", 3),
                ("^ENGINEERING_TABLE", 6),
                ("^IMAGE", 7),
            ] {
                record(&mut file, format!("{k} = {}", n + rel).as_bytes());
            }
        }
        record(&mut file, s.as_bytes());
    }
    let row = |i: u16| {
        let mut r = [0u8; 836];
        r[0] = first;
        let number = if i == 285 { line } else { i };
        r[806..808].copy_from_slice(&number.to_le_bytes());
        r[832..].copy_from_slice(if i == 285 { &suffix } else { &[1, 0, 32, 3] });
        r
    };
    let delta = |p: &[u8]| usize::from(p[0]) + 255 - usize::from(p[1]);
    let mut pixels = [0u32; 256];
    pixels[0] = 639200;
    pixels[usize::from(first)] = 800;
    let mut counts = [0u32; 511];
    for i in 1..=800 {
        for pair in row(i).windows(2) {
            counts[delta(pair)] += 1;
        }
    }
    let histogram = file.len() + 2;
    for h in [&pixels[..], &counts[..]] {
        for chunk in h.chunks(209) {
            record(&mut file, &chunk.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<_>>());
        }
    }
    record(&mut file, &[0; 242]);
    let mut queue: Vec<_> = counts.iter().enumerate().filter(|(_, n)| **n > 0).map(|(i, n)| (*n, vec![i])).collect();
    let mut codes = vec![Vec::new(); 511];
    while queue.len() > 1 {
        queue.sort_by_key(|item| item.0);
        let (a, mut left) = queue.remove(0);
        let (b, right) = queue.remove(0);
        for &i in &left {
            codes[i].push(0);
        }
        for &i in &right {
            codes[i].push(1);
        }
        left.extend(right);
        queue.insert(0, (a + b, left));
    }
    let start = file.len();
    for i in 1..=800 {
        let r = row(i);
        let mut data = vec![r[0], 0];
        for (bit, &v) in r.windows(2).flat_map(|p| codes[delta(p)].iter().rev()).enumerate() {
            data[1 + bit / 8] |= v << (7 - bit % 8);
            if bit % 8 == 7 {
                data.push(0);
            }
        }
        record(&mut file, &data);
    }
    (file, histogram, start)
}

#[test]
fn voyager_checks_variable_records_padding_and_both_histograms() {
    use craft_image_codecs::pds3::imq;
    use sha2::{Digest, Sha256};
    let (mut file, histogram, start) = compressed_exposure(1, [1, 0, 32, 3], 285);
    let read = |f: &[u8]| imq::decode(f, Limits::default());
    let image = read(&file).unwrap();
    assert_eq!(image.pixels.len(), 640000);
    assert!(image.pixels.as_chunks::<800>().0.iter().all(|r| r[0] == 1 && r[1..].iter().all(|&v| v == 0)));
    assert!(image.histogram_matches);
    assert_eq!(image.sample_bit_mask, 0xff);
    assert_eq!(image.ranges[799], 0..800);
    assert!(imq::decode(&file, Limits::new(800, 800, 640000, 639999)).is_err());
    for cut in [0, 1, histogram, start, file.len() - 2, file.len() - 1] {
        assert!(read(&file[..cut]).is_err());
    }
    let n = usize::from(u16::from_le_bytes([file[start], file[start + 1]]));
    for i in [0, histogram + 1028 + 2, start + 2, start + 1 + n] {
        file[i] ^= 1;
        assert!(read(&file).is_err());
        file[i] ^= 1;
    }
    file.push(0);
    assert!(read(&file).is_err());
    file.pop();
    let digest = Sha256::digest(&file).into();
    file[histogram..histogram + 4].copy_from_slice(&639199u32.to_le_bytes());
    assert!(read(&file).is_err());
    assert!(imq::decode_verified(&file, &digest, Limits::default()).is_err());
    assert!(!imq::decode_verified(&file, &Sha256::digest(&file).into(), Limits::default()).unwrap().histogram_matches);
}

#[test]
fn voyager_seven_active_bits_keep_byte_positions_and_engineering_fields() {
    use craft_image_codecs::pds3::imq;
    let (mut file, _, _) = compressed_exposure(254, [1, 0, 32, 3], 285);
    let mask = b"2#11111111#";
    let pos = file.windows(mask.len()).position(|s| s == mask).unwrap();
    file[pos + 9] = b'0';
    let image = imq::decode(&file, Limits::default()).unwrap();
    assert_eq!(image.sample_bit_mask, 0xfe);
    assert_eq!(image.pixels.len(), 640_000);
    assert!(image.pixels.as_chunks::<800>().0.iter().all(|row| row[0] == 254 && row[1..].iter().all(|&x| x == 0)));
    assert_eq!(image.ranges[799], 0..800);
    assert!(image.histogram_matches);
    for bad in [b"2#11111100#", b"2#1111111x#", b"2#00000000#", b"2#01111111#", b"2#11111110?"] {
        file[pos..pos + mask.len()].copy_from_slice(bad);
        assert!(imq::decode(&file, Limits::default()).is_err());
    }
}

#[test]
fn voyager_only_verified_files_can_preserve_lines_with_unknown_validity() {
    use craft_image_codecs::pds3::imq;
    use sha2::{Digest, Sha256};
    let limits = Limits::default();
    for suffix in [[0, 0, 144, 129], [1, 0, 33, 3], [2, 0, 1, 0], [0, 0, 1, 0]] {
        let (f, _, _) = compressed_exposure(59, suffix, 285);
        assert!(imq::decode(&f, limits).is_err());
        assert!(imq::decode_verified(&f, &[0; 32], limits).is_err());
        let image = imq::decode_verified(&f, &Sha256::digest(&f).into(), limits).unwrap();
        assert_eq!(image.invalid_range_lines, [285]);
        assert_eq!(&image.ranges[283..286], &[0..800, 0..0, 0..800]);
        assert_eq!(image.pixels[284 * 800], 59);
        assert!(image.histogram_matches);
    }
    let (fill, _, _) = compressed_exposure(59, [0; 4], 285);
    let image = imq::decode(&fill, limits).unwrap();
    assert!(image.invalid_range_lines.is_empty());
    assert!(image.ranges[284].is_empty());
    let (f, _, _) = compressed_exposure(59, [0; 4], 284);
    assert!(imq::decode_verified(&f, &Sha256::digest(&f).into(), limits).is_err());
}

#[test]
fn voyager_verified_missing_instrument_preserves_the_label_and_checks_scope() {
    use craft_image_codecs::pds3::imq;
    use sha2::{Digest, Sha256};
    let make = |metadata| exposure_with_metadata(83, [1, 0, 32, 3], 285, metadata).0;
    let verified = |bytes: &[u8]| imq::decode_verified(bytes, &Sha256::digest(bytes).into(), Limits::default());
    let file = make("INSTRUMENT_NAME");
    assert!(imq::decode(&file, Limits::default()).is_err());
    assert!(imq::decode_verified(&file, &[0; 32], Limits::default()).is_err());
    let frame = verified(&file).unwrap();
    assert!(frame.label.lines().any(|s| s == "INSTRUMENT_NAME"));
    assert_eq!(frame.pixels, imq::decode(&make("INSTRUMENT_NAME = NARROW_ANGLE_CAMERA"), Limits::default()).unwrap().pixels);
    for other in [
        "SAMPLE_BITS",
        "INSTRUMENT_NAME EXTRA",
        "INSTRUMENT_NAME\nINSTRUMENT_NAME",
        "INSTRUMENT_NAME\nINSTRUMENT_NAME = CAMERA",
        "INSTRUMENT_NAME = CAMERA\nINSTRUMENT_NAME",
    ] {
        assert!(verified(&make(other)).is_err());
    }
    // Move the same intact record into the histogram object.
    let mut nested = file;
    let pos = |word: &[u8]| nested.windows(word.len()).position(|w| w == word).unwrap() - 2;
    let begin = pos(b"INSTRUMENT_NAME");
    let next = pos(b"OBJECT = IMAGE_HISTOGRAM");
    let end = pos(b"ITEMS = 256");
    nested[begin..end].rotate_left(next - begin);
    assert!(verified(&nested).is_err());
}

#[test]
fn assignment_comments_preserve_the_label_and_raster_offset() {
    let plain = product("MSB_INTEGER", &[]);
    let b =
        product("MSB_INTEGER", &[("FIXED_LENGTH", "FIXED_LENGTH /* ' = ( */"), ("request", "/* text */ request"), ("130\n", "130 /* pointer */\n")]);
    let image = decode(&b, Limits::default()).unwrap();
    assert!(image.label.contains("/* ' = ( */"));
    assert!(image.label.contains("/* text */ request"));
    assert_eq!(image.image_offset, 516);
    let end = product("MSB_INTEGER", &[("END_OBJECT = IMAGE\nEND\n", "END_OBJECT = IMAGE\nEND /* done */\n")]);
    assert!(decode(&end, Limits::default()).unwrap().label.ends_with("END /* done */\n"));
    assert_eq!(image.raster(), decode(&plain, Limits::default()).unwrap().raster());
    for invalid in ["FIXED_LENGTH /* open", "OTHER /* FIXED_LENGTH */", "FIXED_LENGTH\nRECORD_TYPE = FIXED_LENGTH /* duplicate */"] {
        assert!(decode(&product("MSB_INTEGER", &[("FIXED_LENGTH", invalid)]), Limits::default()).is_err());
    }
}

#[test]
fn imq_comments_keep_the_original_records_and_quoted_note() {
    use craft_image_codecs::pds3::imq;
    use sha2::{Digest, Sha256};
    let (mut b, _, _) = exposure_with_metadata(83, [1, 0, 32, 3], 285, "NOTE = \"first /* text\nlast */\" /* note */");
    // Grow just the variable-length RECORD_TYPE record. Keep its alignment.
    let first = u16::from_le_bytes([b[0], b[1]]) as usize;
    let p = 2 + first.next_multiple_of(2);
    let old = u16::from_le_bytes([b[p], b[p + 1]]) as usize;
    let value = b"RECORD_TYPE = VARIABLE_LENGTH /* records */";
    let mut record = (value.len() as u16).to_le_bytes().to_vec();
    record.extend_from_slice(value);
    record.resize(record.len().next_multiple_of(2), 0);
    b.splice(p..p + 2 + old.next_multiple_of(2), record);
    let frame = imq::decode(&b, Limits::default()).unwrap();
    assert!(frame.label.contains("VARIABLE_LENGTH /* records */"));
    assert!(frame.label.contains("first /* text\nlast */\" /* note */"));
    assert_eq!(frame.pixels, imq::decode_verified(&b, &Sha256::digest(&b).into(), Limits::default()).unwrap().pixels);
    assert!(imq::decode_verified(&b, &[0; 32], Limits::default()).is_err());
    // Voyager also used the record boundary to terminate a comment.
    b[p + value.len()..p + 2 + value.len()].fill(b' ');
    assert_eq!(imq::decode(&b, Limits::default()).unwrap().pixels, frame.pixels);
}

fn voyager_with_header(from: &str, to: &str) -> bool {
    use craft_image_codecs::pds3::decode_detached;
    use sha2::{Digest, Sha256};
    let (label, mut file) = voyager_raw();
    let header = std::str::from_utf8(&file[..1024]).unwrap().trim_end_matches('\0');
    assert!(header.contains(from));
    let modified = header.replace(from, to);
    file[..1024].fill(0);
    file[..modified.len()].copy_from_slice(modified.as_bytes());
    decode_detached(label.as_bytes(), "C1234506_RAW.IMG", &file, &Sha256::digest(&file).into(), Limits::default()).is_ok()
}

#[test]
fn voyager_continuation_flag_is_a_system_item() {
    for fake in ["EOL=0 NOTE=' EOL=1 '", "EOL=0 PROPERTY='DATA' EOL=1", "EOL=1 EOL=0", "NOTE=' EOL=1 '"] {
        assert!(!voyager_with_header("EOL=1", fake), "{fake}");
    }
    assert!(voyager_with_header("EOL=1", "NOTE=' TASK=other ' EOL = 1"));
}

#[test]
fn voyager_clock_must_come_from_the_history_item() {
    let field = "LAB02='VGR-1   FDS 12345.06   '";
    for fake in [
        "LAB02='VGR-2   FDS 54321.00   ' NOT_LAB02='VGR-1   FDS 12345.06   '",
        "NOTE=' LAB02=''VGR-1   FDS 12345.06   '' '",
        "LAB02='VGR-1   FDS 12345.06   ' LAB02='VGR-2   FDS 54321.00   '",
        "LAB02='VGR-1   FDS 12345.067 '",
    ] {
        assert!(!voyager_with_header(field, fake), "{fake}");
    }
    assert!(!voyager_with_header("TASK='TEST'", "PROPERTY='TEST'"));
    assert!(voyager_with_header(field, "LAB02 = 'VGR-1   FDS 12345.06   '"));
}
