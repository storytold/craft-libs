//! The camera's own statements about curve, gamut and capture rate, built by hand in the two
//! places cameras put them: a `meta` box with XML after `moov`, and named keys in `moov/meta`.

use craft_media::camera_meta::{self, CameraData};

fn boxed(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut out = (payload.len() as u32 + 8).to_be_bytes().to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(payload);
    out
}

fn handler(kind: &[u8; 4]) -> Vec<u8> {
    let mut p = vec![0; 8];
    p.extend_from_slice(kind);
    p.extend_from_slice(&[0; 13]);
    boxed(b"hdlr", &p)
}

fn xml(gamma: &str, gamut: &str, captured: &str, stored: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<NonRealTimeMeta xmlns=\"urn:example:nonRealTimeMeta:ver.2.20\">\
         <VideoFormat><VideoFrame captureFps=\"{captured}\" formatFps=\"{stored}\"/></VideoFormat>\
         <AcquisitionRecord><Group name=\"CameraUnitMetadataSet\">\
         <Item name=\"CaptureGammaEquation\" value=\"{gamma}\"/><Item name=\"CaptureColorPrimaries\" value=\"{gamut}\"/>\
         </Group></AcquisitionRecord></NonRealTimeMeta>"
    )
}

/// `ftyp`, `moov` (holding `in_moov`), `mdat`, then `after` at the top level.
fn file(in_moov: &[u8], after: &[u8]) -> Vec<u8> {
    let mut f = boxed(b"ftyp", b"XAVC\0\0\0\0");
    f.extend(boxed(b"moov", in_moov));
    f.extend(boxed(b"mdat", &[7; 100]));
    f.extend_from_slice(after);
    f
}

/// The top-level box of the XML cameras: an ISO `meta` (version and flags first).
fn top_meta(text: &str) -> Vec<u8> {
    let mut p = vec![0; 4];
    p.extend(handler(b"nrtm"));
    let mut x = vec![0; 4];
    x.extend_from_slice(text.as_bytes());
    x.push(0);
    p.extend(boxed(b"xml ", &x));
    boxed(b"meta", &p)
}

/// A QuickTime-style `moov/meta` with named keys and UTF-8 values.
fn keys_meta(entries: &[(&str, &str)]) -> Vec<u8> {
    let mut keys = vec![0; 4];
    keys.extend((entries.len() as u32).to_be_bytes());
    let mut list = Vec::new();
    for (i, (key, value)) in entries.iter().enumerate() {
        keys.extend(boxed(b"mdta", key.as_bytes()));
        let mut data = vec![0, 0, 0, 1, 0, 0, 0, 0];
        data.extend_from_slice(value.as_bytes());
        list.extend(boxed(&(i as u32 + 1).to_be_bytes(), &boxed(b"data", &data)));
    }
    let mut p = handler(b"mdta");
    p.extend(boxed(b"keys", &keys));
    p.extend(boxed(b"ilst", &list));
    boxed(b"meta", &p)
}

fn read(bytes: &[u8]) -> CameraData {
    camera_meta::read(bytes)
}

#[test]
fn the_box_after_the_movie_header_names_curve_gamut_and_rates() {
    let data = read(&file(&[], &top_meta(&xml("s-log3", "s-gamut3", "100.00p", "25p"))));
    let color = data.color.expect("colour");
    assert_eq!((color.curve.as_str(), color.gamut.as_str(), color.log), ("S-Log3", "S-Gamut3", true));
    assert!(color.others.is_empty());
    let rate = data.rate.expect("rate");
    assert!(rate.captured > rate.stored * 3.9 && rate.captured < rate.stored * 4.1);

    let look = read(&file(&[], &top_meta(&xml("s-cinetone", "rec709", "25.00p", "25p")))).color.expect("colour");
    assert_eq!((look.curve.as_str(), look.gamut.as_str(), look.log), ("S-Cinetone", "Rec.709", false));
    let cine = camera_meta::from_xml(xml("S-LOG3-CINE", "S-Gamut3-Cine", "25.00p", "25p").as_bytes()).color.expect("colour");
    assert_eq!((cine.curve.as_str(), cine.gamut.as_str()), ("S-Log3", "S-Gamut3.Cine"));
}

#[test]
fn a_phones_log_mark_is_read_and_a_disagreeing_field_is_listed() {
    let entries =
        [("com.samsung.android.logvideo", "track_ID=1, version=V1.0, gamut=BT.2020"), ("com.blackmagic-design.camera.video.colorTransfer", "HLG")];
    let color = read(&file(&keys_meta(&entries), &[])).color.expect("colour");
    assert_eq!((color.curve.as_str(), color.gamut.as_str(), color.log), ("Samsung Log", "BT.2020", true));
    assert_eq!(color.others, ["HLG"]);
    // other writers put the same keys one level down, in `moov/udta`
    assert_eq!(read(&file(&boxed(b"udta", &keys_meta(&entries)), &[])).color, Some(color));
}

#[test]
fn a_file_without_camera_data_says_nothing() {
    for bytes in [file(&[], &[]), file(&keys_meta(&[("com.apple.quicktime.title", "a title")]), &[]), file(&[], &top_meta("<Other/>")), Vec::new()] {
        assert_eq!(read(&bytes), CameraData::default());
    }
}

#[test]
fn damaged_and_oversized_boxes_are_skipped_without_a_panic() {
    let good = file(&keys_meta(&[("com.samsung.android.logvideo", "gamut=BT.2020")]), &top_meta(&xml("s-log3", "s-gamut3", "25p", "25p")));
    for end in 0..good.len() {
        let _ = read(&good[..end]);
    }
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    for _ in 0..4000 {
        let mut bytes = good.clone();
        for _ in 0..4 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let at = seed as usize % bytes.len();
            bytes[at] = (seed >> 32) as u8;
        }
        let _ = read(&bytes);
    }
    // a `meta` box that claims 2 GB is not read
    let mut huge = file(&[], &[]);
    huge.extend(0x8000_0000u32.to_be_bytes());
    huge.extend_from_slice(b"meta");
    huge.extend_from_slice(&[0; 64]);
    assert_eq!(read(&huge), CameraData::default());
}

#[test]
fn all_named_keys_of_a_file_share_one_budget() {
    // two `meta` boxes that nearly fill the megabyte, then the mark: nothing is left for it
    let long = "x".repeat(524_150);
    let filler = keys_meta(&[("com.apple.quicktime.title", long.as_str())]);
    let mut moov = filler.repeat(2);
    moov.extend(keys_meta(&[("com.samsung.android.logvideo", "gamut=BT.2020")]));
    assert_eq!(read(&file(&moov, &[])).color, None);
}

#[test]
fn a_recording_apps_curve_is_read_without_a_phone_mark_and_listed_once() {
    let alone = [("com.blackmagic-design.camera.video.colorTransfer", "HLG")];
    assert_eq!(read(&file(&keys_meta(&alone), &[])).color.expect("colour").curve, "HLG");
    let same = [("com.samsung.android.logvideo", "gamut=BT.2020"), ("com.blackmagic-design.camera.video.colorTransfer", "Samsung Log")];
    assert!(read(&file(&keys_meta(&same), &[])).color.expect("colour").others.is_empty());
}

#[test]
fn an_interlaced_rate_counts_fields() {
    let rate = camera_meta::from_xml(xml("s-log3", "s-gamut3", "59.94i", "50i").as_bytes()).rate.expect("rate");
    assert!(rate.captured < 30.0 && rate.stored < 25.5, "{rate:?}");
}
