use super::*;
use crate::focus::{HEADER_PREFIX, HeaderRead, read_header};
use craft_tiff::{ByteOrder, IfdBuilder, TiffWriter, Value, tags as t};

/// Store `p` as the `0x94xx`/`0x9050` blocks do: `p³ mod 249`, bytes from 249 as they are.
fn encipher(p: u8) -> u8 {
    if p >= 249 { p } else { (u32::from(p).pow(3) % 249) as u8 }
}

/// A header-less (ARW-style) Sony maker note for `model`: the `0x9400` block with `electronic` at bytes 0x43 and
/// 0xd8, `0x201a` = `front_curtain`, and the `0x9050` block holding `count` at 0x0a, all as an a7 V writes them.
fn file(model: &str, electronic: (u8, u8), front_curtain: u32, count: u32) -> Vec<u8> {
    let order = ByteOrder::Little;
    let mut b9400 = vec![encipher(0); A7V_9400_LEN];
    (b9400[0x43], b9400[0xd8]) = (encipher(electronic.0), encipher(electronic.1));
    let mut b9050 = vec![encipher(0); A7V_9050_LEN];
    for (i, v) in count.to_le_bytes().into_iter().enumerate() {
        b9050[0x0a + i] = encipher(v);
    }
    // the IFD (three entries), then the two blocks; their offsets count from the TIFF start, found below
    let mut note = Vec::new();
    order.put_u16(&mut note, 3);
    order.put_u16(&mut note, FRONT_CURTAIN);
    order.put_u16(&mut note, 4);
    order.put_u32(&mut note, 1);
    order.put_u32(&mut note, front_curtain);
    let mut slots = Vec::new();
    for (tag, len) in [(TAG_9050, b9050.len()), (crate::sequence::TAG_9400, b9400.len())] {
        order.put_u16(&mut note, tag);
        order.put_u16(&mut note, 7);
        order.put_u32(&mut note, len as u32);
        slots.push(note.len());
        order.put_u32(&mut note, 0);
    }
    order.put_u32(&mut note, 0);
    let at = [note.len(), note.len() + b9050.len()];
    note.extend_from_slice(&b9050);
    note.extend_from_slice(&b9400);
    let build = |note: &[u8]| {
        let mut exif = IfdBuilder::new();
        exif.set(t::MAKER_NOTE, Value::Undefined(note.to_vec()));
        let mut ifd0 = IfdBuilder::new();
        ifd0.set(t::MAKE, Value::Ascii("SONY".into()));
        ifd0.set(t::MODEL, Value::Ascii(model.into()));
        ifd0.set_child(t::EXIF_IFD, exif);
        TiffWriter { order, bigtiff: false }.write(&[ifd0]).unwrap()
    };
    let first = build(&note);
    let base = first.windows(note.len()).position(|w| w == note.as_slice()).unwrap();
    for (slot, off) in slots.into_iter().zip(at) {
        note[slot..slot + 4].copy_from_slice(&((base + off) as u32).to_le_bytes());
    }
    build(&note)
}

fn read(f: &[u8]) -> Option<Shutter> {
    crate::read_exif(f).shutter
}

#[test]
fn an_a7v_frame_names_its_shutter() {
    let efc = read(&file("ILCE-7M5", (0, 0), 1, 3907)).unwrap();
    let mech = read(&file("ILCE-7M5", (0, 0), 0, 3908)).unwrap();
    let elec = read(&file("ILCE-7M5", (1, 1), 0, 3908)).unwrap();
    assert_eq!([efc.kind, mech.kind, elec.kind], [ShutterKind::ElectronicFrontCurtain, ShutterKind::Mechanical, ShutterKind::Electronic]);
    // the count comes with a mechanical release and moves with it; an electronic frame's bytes are no count
    assert!(mech.count > efc.count && efc.count.is_some());
    assert_eq!(elec.count, None);
    assert_eq!(read(&file("ILCE-7M5", (0, 0), 0, 0)).unwrap().count, None, "zero is no count");
}

#[test]
fn other_bodies_and_unchecked_values_name_no_shutter() {
    assert!(read(&file("ILCE-7M5", (1, 1), 0, 1)).is_some());
    assert_eq!(read(&file("ILCE-1", (1, 1), 0, 1)), None, "another body's blocks aren't known");
    assert_eq!(read(&file("ILCE-7M5", (1, 0), 0, 1)), None, "the two shutter bytes disagree");
    assert_eq!(read(&file("ILCE-7M5", (2, 2), 0, 1)), None);
    assert_eq!(read(&file("ILCE-7M5", (0, 0), 5, 1)), None, "a front-curtain value not seen on files");
}

fn header_read(f: &[u8]) -> HeaderRead {
    read_header(f.len() as u64, &mut |off, buf: &mut [u8]| {
        let s = off as usize;
        buf.copy_from_slice(&f[s..s + buf.len()]);
        Ok(())
    })
    .unwrap()
}

#[test]
fn the_header_read_names_the_same_shutter() {
    let f = file("ILCE-7M5", (0, 0), 1, 3907);
    let r = header_read(&f);
    assert!(r.shutter.is_some());
    assert_eq!(r.shutter, read(&f));
}

/// `f` with its `0x9050` block moved to the end of the file, past the first read, and said to be `len` bytes.
fn with_far_9050(mut f: Vec<u8>, len: usize) -> Vec<u8> {
    let entry = [&TAG_9050.to_le_bytes()[..], &7u16.to_le_bytes(), &(A7V_9050_LEN as u32).to_le_bytes()].concat();
    let at = f.windows(entry.len()).position(|w| w == entry.as_slice()).unwrap();
    let old = u32::from_le_bytes(f[at + 8..at + 12].try_into().unwrap()) as usize;
    let mut block = f[old..old + A7V_9050_LEN].to_vec();
    block.resize(len, 0);
    f.resize(f.len() + 2 * HEADER_PREFIX as usize, 0);
    let new = f.len() as u32;
    f[at + 4..at + 8].copy_from_slice(&(len as u32).to_le_bytes());
    f[at + 8..at + 12].copy_from_slice(&new.to_le_bytes());
    f.extend_from_slice(&block);
    f
}

/// A `0x9050` block of a length the decoder doesn't read is not fetched, however long the file says it is:
/// the header read still names the shutter a whole-file read names. At the a7 V's length it is fetched from
/// wherever it lies, and the count comes with it.
#[test]
fn a_count_block_the_decoder_does_not_read_costs_the_header_read_nothing() {
    let mech = file("ILCE-7M5", (0, 0), 0, 3908);
    for len in [3 << 20, 200] {
        let f = with_far_9050(mech.clone(), len);
        assert_eq!(read(&f), Some(Shutter { kind: ShutterKind::Mechanical, count: None }), "{len}");
        let r = header_read(&f);
        assert_eq!(r.shutter, read(&f), "{len}");
        assert!(r.bytes_read <= HEADER_PREFIX, "{len}: read {} bytes", r.bytes_read);
    }
    let f = with_far_9050(mech, A7V_9050_LEN);
    assert!(read(&f).is_some_and(|s| s.count.is_some()));
    assert_eq!(header_read(&f).shutter, read(&f));
}
