//! Round trips, the writer's layout and the reader's loop bounds. `tests/ported.rs` holds the
//! tests for the behaviour taken from the other readers this crate replaces.

use super::*;

mod hostile;
mod ported;

std::thread_local! {
    /// The name operations this thread has done: `compare_names` calls, sibling keys made by
    /// `write::name_key`, and comparisons of two such keys.
    static NAME_WORK: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The sectors this thread has visited while it followed sector chains.
    static CHAIN_STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Count one visited sector of a chain (called by `CompoundFile::follow_chain` in test builds).
pub(crate) fn count_chain_step() {
    CHAIN_STEPS.with(|n| n.set(n.get() + 1));
}

fn chain_steps() -> usize {
    CHAIN_STEPS.with(|n| n.get())
}

/// Count one name operation (called by `compare_names`, `write::name_key` and the keys' `eq` in
/// test builds).
pub(crate) fn count_name_work() {
    NAME_WORK.with(|n| n.set(n.get() + 1));
}

fn name_work() -> usize {
    NAME_WORK.with(|n| n.get())
}

fn pattern(n: usize, seed: u8) -> Vec<u8> {
    (0..n).map(|i| (i as u32).wrapping_mul(31).wrapping_add(seed as u32) as u8).collect()
}

/// A tree with mini and regular streams, nested storages and many siblings.
fn sample(version: Version, siblings: usize) -> (Vec<u8>, Vec<(String, Vec<u8>)>) {
    let mut w = Writer::new(version);
    w.set_clsid(Writer::ROOT, [7; 16]);
    let mut expect = Vec::new();
    let a = w.storage(Writer::ROOT, "Header-2", [1; 16]).unwrap();
    let b = w.storage(a, "Content-3b03", [2; 16]).unwrap();
    for (i, size) in [0usize, 1, 63, 64, 65, 4095, 4096, 4097, 20_000].iter().enumerate() {
        let name = format!("s{i}");
        let data = pattern(*size, i as u8);
        w.stream(b, &name, data.clone()).unwrap();
        expect.push((format!("Header-2/Content-3b03/{name}"), data));
    }
    for i in 0..siblings {
        let name = format!("Mobs-1901{{{i:x}}}");
        let s = w.storage(Writer::ROOT, &name, [3; 16]).unwrap();
        let data = pattern(10 + i * 7, 99);
        w.stream(s, "properties", data.clone()).unwrap();
        expect.push((format!("{name}/properties"), data));
    }
    (w.finish(), expect)
}

fn check(bytes: &[u8], expect: &[(String, Vec<u8>)]) {
    let cf = CompoundFile::open(bytes).unwrap();
    assert_eq!(cf.root().clsid, [7; 16]);
    for (path, data) in expect {
        assert_eq!(&cf.read_path(path).unwrap(), data, "{path}");
    }
    let h = cf.find("Header-2").unwrap();
    assert_eq!(cf.entries[h].clsid, [1; 16]);
    assert_eq!(cf.entries[h].kind, EntryKind::Storage);
    // children come back sorted in CFB order
    for e in &cf.entries {
        for w in e.children.windows(2) {
            assert!(compare_names(&cf.entries[w[0]].name, &cf.entries[w[1]].name).is_lt());
        }
    }
}

/// Every path from a node to a nil leaf has the same number of black nodes, and no red node has
/// a red child.
fn check_red_black(bytes: &[u8]) {
    let cf = CompoundFile::open(bytes).unwrap();
    let raw = |i: u32| -> (u32, u32, u8) {
        let ss = cf.sector_size();
        let dir_start = u32::from_le_bytes(bytes[48..52].try_into().unwrap());
        // the writer stores the directory contiguously
        let at = (dir_start as usize + 1) * ss + i as usize * 128;
        let e = &bytes[at..at + 128];
        (u32::from_le_bytes(e[68..72].try_into().unwrap()), u32::from_le_bytes(e[72..76].try_into().unwrap()), e[67])
    };
    fn black_height(raw: &dyn Fn(u32) -> (u32, u32, u8), n: u32, parent_red: bool) -> usize {
        if n == NOSTREAM {
            return 1;
        }
        let (l, r, c) = raw(n);
        let red = c == 0;
        assert!(!(red && parent_red), "red node with a red parent");
        let hl = black_height(raw, l, red);
        let hr = black_height(raw, r, red);
        assert_eq!(hl, hr, "unbalanced black height");
        hl + usize::from(!red)
    }
    let dir_start = u32::from_le_bytes(bytes[48..52].try_into().unwrap());
    let ss = cf.sector_size();
    for i in 0..cf.entries.len() {
        let at = (dir_start as usize + 1) * ss + i * 128;
        let child = u32::from_le_bytes(bytes[at + 76..at + 80].try_into().unwrap());
        if child != NOSTREAM {
            let (_, _, c) = raw(child);
            assert_eq!(c, 1, "tree roots are black");
            black_height(&raw, child, false);
        }
    }
}

#[test]
fn round_trip_v3_and_v4() {
    for v in [Version::V3, Version::V4] {
        for n in [0, 1, 2, 3, 7, 8, 40] {
            let (bytes, expect) = sample(v, n);
            assert_eq!(bytes.len() % v_sector(v), 0);
            check(&bytes, &expect);
            check_red_black(&bytes);
        }
    }
}

fn v_sector(v: Version) -> usize {
    if v == Version::V3 { 512 } else { 4096 }
}

#[test]
fn large_file_needs_difat() {
    // > 109 FAT sectors with 512-byte sectors: 109 * 128 sectors * 512 bytes ≈ 7.1 MB
    let mut w = Writer::new(Version::V3);
    let big = pattern(7_500_000, 5);
    w.stream(Writer::ROOT, "big", big.clone()).unwrap();
    w.stream(Writer::ROOT, "small", vec![1, 2, 3]).unwrap();
    let b = w.finish();
    let n_difat = u32::from_le_bytes(b[72..76].try_into().unwrap());
    assert!(n_difat >= 1);
    let cf = CompoundFile::open(&b).unwrap();
    assert_eq!(cf.read_path("big").unwrap(), big);
    assert_eq!(cf.read_path("small").unwrap(), vec![1, 2, 3]);
}

#[test]
fn unicode_names() {
    let mut w = Writer::default();
    w.stream(Writer::ROOT, "Ünïcødé ストリーム", vec![9; 10]).unwrap();
    let b = w.finish();
    let cf = CompoundFile::open(&b).unwrap();
    assert_eq!(cf.read_path("üNÏCØDÉ ストリーム").unwrap(), vec![9; 10]);
}

#[test]
fn simple_uppercase_names_fold_case_insensitively() {
    // §2.6.4 uppercases one UTF-16 code unit with the Unicode simple mapping. The full mapping
    // of U+1F80..U+1F87, U+1F90..U+1F97 and U+1FA0..U+1FA7 expands to a base letter and U+0399,
    // so these characters stayed unfolded while their titlecase forms did not.
    let mut pairs = Vec::new();
    for base in [0x1F80, 0x1F90, 0x1FA0] {
        for i in 0..8 {
            pairs.push((char::from_u32(base + i).unwrap(), char::from_u32(base + i + 8).unwrap()));
        }
    }
    for (lower, upper) in [(0x1FB3, 0x1FBC), (0x1FC3, 0x1FCC), (0x1FF3, 0x1FFC)] {
        pairs.push((char::from_u32(lower).unwrap(), char::from_u32(upper).unwrap()));
    }

    let mut w = Writer::default();
    for &(lower, upper) in &pairs {
        assert!(compare_names(&upper.to_string(), &lower.to_string()).is_eq(), "{lower:?} and {upper:?}");
        w.stream(Writer::ROOT, &upper.to_string(), vec![4; 4]).unwrap();
        assert!(w.stream(Writer::ROOT, &lower.to_string(), vec![]).is_err(), "duplicate {lower:?}");
    }
    let b = w.finish();
    let cf = CompoundFile::open(&b).unwrap();
    for &(lower, _) in &pairs {
        assert_eq!(cf.read_path(&lower.to_string()).unwrap(), vec![4; 4], "{lower:?}");
    }
}

fn put_u32(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

/// A 512-byte header (§2.2) with sector shift `shift`: no directory, mini FAT or DIFAT chain, and
/// all 109 FAT slots free. Tests fill in the fields they attack.
fn bare_header(shift: u16) -> Vec<u8> {
    let mut h = vec![0u8; 512];
    h[..8].copy_from_slice(&SIGNATURE);
    h[24..26].copy_from_slice(&0x3Eu16.to_le_bytes());
    h[26..28].copy_from_slice(&(if shift == 9 { 3u16 } else { 4 }).to_le_bytes());
    h[28..30].copy_from_slice(&0xFFFEu16.to_le_bytes());
    h[30..32].copy_from_slice(&shift.to_le_bytes());
    h[32..34].copy_from_slice(&6u16.to_le_bytes());
    for at in [48, 60, 68] {
        put_u32(&mut h, at, ENDOFCHAIN);
    }
    put_u32(&mut h, 56, MINI_STREAM_CUTOFF);
    h[76..].fill(0xFF);
    h
}

/// A DIFAT sector that names no FAT sector and points to itself. The loop guard used to be the
/// header's DIFAT sector count (up to 2^32 - 1), so this 1 KB file kept `open` busy for 14-16 s here (minutes with `u32::MAX`), reading a sector each pass. A DIFAT
/// chain cannot be longer than the file, so the walk now stops after as many passes as the file
/// has sectors (1024 / 512 + 1 = 3 here) and fails on the 4th.
#[test]
fn difat_self_loop_fails_fast() {
    let mut b = bare_header(9);
    put_u32(&mut b, 44, 1); // one FAT sector, to be found through the DIFAT
    put_u32(&mut b, 68, 0); // first DIFAT sector
    put_u32(&mut b, 72, 100_000_000); // claimed DIFAT sector count (inflates the old loop bound)
    let mut difat = vec![0xFF; 512]; // no FAT sector numbers...
    put_u32(&mut difat, 508, 0); // ...and the next DIFAT sector is this one
    b.extend_from_slice(&difat);
    // The message names the bound the walk stopped at: the file's 3 sectors, not the header's
    // 100,000,000 (the old guard allowed 100,000,003 passes).
    let expect = format!("DIFAT chain loops: more than 3 sectors in a {}-byte file", b.len());
    assert_eq!(CompoundFile::open(&b).unwrap_err(), Error::Invalid(expect));
}

/// All 109 header slots name the same FAT sector, so the FAT would be 109 copies of it. The
/// reader used to build that FAT and then follow a looping directory chain through it, appending
/// a sector per FAT entry before failing: a 457 MB buffer per open of this 450 KB file. No file
/// lists a FAT sector twice, so the list is refused before any of it is read.
#[test]
fn duplicated_fat_sector_is_refused() {
    let ss = 4096;
    let mut b = bare_header(12);
    put_u32(&mut b, 44, 109); // FAT sectors: the 109 header slots...
    for i in 0..109 {
        put_u32(&mut b, 76 + i * 4, 0); // ...all naming sector 0
    }
    put_u32(&mut b, 48, 0); // the directory starts at sector 0
    b.resize(ss, 0);
    let mut fat = vec![0xFF; ss];
    put_u32(&mut fat, 0, 0); // FAT[0] = 0: sector 0 is followed by itself
    b.extend_from_slice(&fat);
    b.resize(110 * ss, 0); // big enough for 109 FAT sectors to pass the size check
    assert_eq!(CompoundFile::open(&b).unwrap_err(), Error::Invalid("FAT sector 0 is listed twice".into()));
}

/// A directory chain that loops (sector 1 → 1) stops after as many sectors as the file has, not
/// after as many as the FAT has entries.
#[test]
fn looping_directory_chain_fails_fast() {
    let mut b = bare_header(9);
    put_u32(&mut b, 44, 1);
    put_u32(&mut b, 76, 0); // the FAT is sector 0
    put_u32(&mut b, 48, 1); // the directory starts at sector 1
    let mut fat = vec![0xFF; 512];
    put_u32(&mut fat, 0, FATSECT);
    put_u32(&mut fat, 4, 1); // FAT[1] = 1
    b.extend_from_slice(&fat);
    b.resize(3 * 512, 0);
    let expect = format!("sector chain loops: more than 4 sectors in a {}-byte file", b.len());
    assert_eq!(CompoundFile::open(&b).unwrap_err(), Error::Invalid(expect));
}

/// Positive control for the chain bound: the longest chains a file can hold still read back, in
/// both versions: a directory (read without a size limit) and a stream, each filling every sector
/// but the header and the FAT (and the directory, for the stream).
#[test]
fn chains_filling_the_file_still_read() {
    for v in [Version::V3, Version::V4] {
        let ss = v_sector(v);
        let mut w = Writer::new(v);
        for i in 0..1000 {
            w.stream(Writer::ROOT, &format!("e{i}"), Vec::new()).unwrap();
        }
        let b = w.finish();
        assert!(b.len() / ss <= (1001 * 128usize).div_ceil(ss) + 3, "header, directory, FAT");
        let cf = CompoundFile::open(&b).unwrap();
        assert_eq!(cf.root().children.len(), 1000);
        assert_eq!(cf.read_path("e999").unwrap(), Vec::<u8>::new());

        let mut w = Writer::new(v);
        let data = pattern(64 * ss, 3);
        w.stream(Writer::ROOT, "big", data.clone()).unwrap();
        let b = w.finish();
        assert_eq!(b.len(), (1 + 64 + 2) * ss, "header, stream, directory, FAT");
        assert_eq!(CompoundFile::open(&b).unwrap().read_path("big").unwrap(), data);
    }
}

#[test]
fn span_is_checked() {
    use crate::read::span;
    assert_eq!(span(0, 1, 512), Some((512, 1024)));
    assert_eq!(span(3, 0, 64), Some((192, 256)));
    // On a 32-bit `usize` these are the overflows of `sector` and `read_mini_chain`; the checked
    // arithmetic is the same code on 64-bit, so usize::MAX exercises it here. (A real 32-bit
    // target is not run.)
    assert_eq!(span(usize::MAX, 1, 512), None);
    assert_eq!(span(usize::MAX, 0, 64), None);
    assert_eq!(span(usize::MAX / 64, 0, 64), None, "start fits, end does not");
    assert_eq!(span(usize::MAX - 1, 1, 1), None);
}

/// Adding a child does a few name operations however many siblings it has: it makes one key for the
/// duplicate check and does not compare the name, or its key, with every sibling. Comparing the new
/// name with every sibling made adding n children O(n^2), and 20 000 children in one storage took
/// about a minute. The hash lookup compares keys only when their hashes nearly match, so the bound
/// allows a few operations per child; a sibling scan does 20 000 per child on average.
#[test]
fn adding_many_children_is_not_quadratic() {
    let mut w = Writer::new(Version::V3);
    let before = name_work();
    for i in 0..40_000 {
        w.stream(Writer::ROOT, &format!("{i}"), vec![1]).unwrap();
    }
    let work = name_work() - before;
    assert!(work <= 4 * 40_000, "adding 40 000 children did {work} name operations, more than 4 per child");
}

/// Name lookups go through a sorted per-storage index: every child of a wide storage resolves
/// (in any case), and a hostile file whose sibling tree is out of order still resolves by name,
/// with the first child in tree order winning a duplicated name.
#[test]
fn child_lookup_uses_a_sorted_index() {
    let mut w = Writer::default();
    for i in 0..2000 {
        w.stream(Writer::ROOT, &format!("m{i}"), vec![i as u8]).unwrap();
    }
    let b = w.finish();
    let cf = CompoundFile::open(&b).unwrap();
    for i in (0..2000).step_by(37) {
        let id = cf.child(0, &format!("M{i}")).unwrap();
        assert_eq!(cf.read(id).unwrap(), vec![i as u8]);
    }
    assert_eq!(cf.child(0, "m2000"), None);
    assert_eq!(cf.child(12345, "m1"), None);

    let mut w = Writer::default();
    for name in ["aa", "bb", "cc"] {
        w.stream(Writer::ROOT, name, name.as_bytes().to_vec()).unwrap();
    }
    let mut b = w.finish();
    let utf16 = |s: &str| s.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
    let at = |b: &[u8], s: &str| b.windows(4).position(|w| w == utf16(s)).unwrap();
    // swap the names "aa" and "cc": the tree's in-order walk is now cc, bb, aa
    let (a, c) = (at(&b, "aa"), at(&b, "cc"));
    b[a..a + 4].copy_from_slice(&utf16("cc"));
    b[c..c + 4].copy_from_slice(&utf16("aa"));
    let cf = CompoundFile::open(&b).unwrap();
    let names: Vec<&str> = cf.root().children.iter().map(|&c| cf.entries[c].name.as_str()).collect();
    assert_eq!(names, ["cc", "bb", "aa"]);
    assert_eq!(cf.read_path("AA").unwrap(), b"cc");
    assert_eq!(cf.read_path("cc").unwrap(), b"aa");
    assert_eq!(cf.read_path("bb").unwrap(), b"bb");
    // a duplicated name resolves to the first child in tree order
    let bb = at(&b, "bb");
    b[bb..bb + 4].copy_from_slice(&utf16("cc"));
    let cf = CompoundFile::open(&b).unwrap();
    assert_eq!(cf.read_path("cc").unwrap(), b"aa");
}

#[test]
fn directory_chain_terminated_by_freesect_is_readable() {
    let bytes = write_streams(Version::V3, &[("s", &[0u8; 100])]).unwrap();
    let mut b = bytes.clone();
    let fat_sector = u32::from_le_bytes(b[76..80].try_into().unwrap()) as usize;
    let mut d = u32::from_le_bytes(b[48..52].try_into().unwrap());
    loop {
        let off = 512 + fat_sector * 512 + d as usize * 4;
        let next = u32::from_le_bytes(b[off..off + 4].try_into().unwrap());
        if next == ENDOFCHAIN {
            break;
        }
        d = next;
    }
    let off = 512 + fat_sector * 512 + d as usize * 4;
    b[off..off + 4].copy_from_slice(&FREESECT.to_le_bytes());
    let cf = CompoundFile::open(&b).unwrap();
    assert_eq!(cf.read_path("s").unwrap(), vec![0u8; 100]);
    assert!(directory_names(&b, &Limits::default()).is_some());
}

fn get_u32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// Move the last directory sector of a small file `f` (one FAT sector) to the end of the file, as
/// writers that grow the directory last lay it out. Returns where it now starts.
fn move_last_directory_sector_to_end(f: &mut Vec<u8>, ss: usize) -> usize {
    let fat_at = |f: &[u8], sector: u32| (get_u32(f, 76) as usize + 1) * ss + sector as usize * 4;
    let (mut pointer, mut last) = (48, get_u32(f, 48));
    while get_u32(f, fat_at(f, last)) <= MAXREGSECT {
        pointer = fat_at(f, last);
        last = get_u32(f, pointer);
    }
    let new = (f.len() / ss - 1) as u32;
    assert!((new as usize) < ss / 4, "the new sector has an entry in the one FAT sector");
    assert_eq!(get_u32(f, fat_at(f, new)), FREESECT);
    let start = f.len();
    f.extend_from_within((last as usize + 1) * ss..(last as usize + 2) * ss);
    let end = get_u32(f, fat_at(f, last));
    for (at, value) in [(fat_at(f, new), end), (fat_at(f, last), FREESECT), (pointer, new)] {
        put_u32(f, at, value);
    }
    start
}

/// A file that ends inside its last directory sector opens, without the entries after the end.
/// `directory_complete` tells a cut (inside an entry, or before an entry that is still linked)
/// from a last sector its writer did not pad.
#[test]
fn directory_complete_tells_a_cut_directory_from_an_unpadded_one() {
    // The directory's last sector holds 3 of 4, 3 of 32 and 2 of 4 entries.
    for (version, streams) in [(Version::V3, 2), (Version::V4, 2), (Version::V3, 5)] {
        let ss = v_sector(version);
        let mut w = Writer::new(version);
        for i in 0..streams {
            w.stream(Writer::ROOT, &format!("s{i}"), vec![i as u8; 10]).unwrap();
        }
        let written = w.finish();
        assert!(CompoundFile::open(&written).unwrap().directory_complete());
        let mut f = written.clone();
        let start = move_last_directory_sector_to_end(&mut f, ss);
        let used = streams + 1;
        let in_last = used - (used - 1) / (ss / 128) * (ss / 128);
        let found = |cf: &CompoundFile| (0..streams).filter(|i| cf.has_stream(&format!("s{i}"))).count();

        let whole = CompoundFile::open(&f).unwrap();
        assert!(whole.directory_complete());
        assert_eq!(found(&whole), streams);
        // The writer did not pad the sector after its last entry.
        let unpadded = CompoundFile::open(&f[..start + in_last * 128]).unwrap();
        assert!(unpadded.directory_complete(), "{version:?} {streams}");
        assert_eq!(found(&unpadded), streams);
        // Cut inside the last entry in use, and inside an unused one after it.
        for cut in [start + (in_last - 1) * 128 + 64, start + in_last * 128 + 1] {
            let cf = CompoundFile::open(&f[..cut]).unwrap();
            assert!(!cf.directory_complete(), "{version:?} {streams} cut at {cut}");
        }
        // Cut between two entries: the one after the cut is still linked.
        let between = CompoundFile::open(&f[..start + (in_last - 1) * 128]).unwrap();
        assert!(!between.directory_complete(), "{version:?} {streams}");
        assert!(found(&between) < streams);
        // Nothing of the sector is left: not a compound file that opens.
        assert!(CompoundFile::open(&f[..start]).is_err());

        // A link to an entry past the directory's sectors is damage, not a cut.
        let mut stray = written;
        let dir = (get_u32(&stray, 48) as usize + 1) * ss;
        let leftmost = (1..used).map(|i| dir + i * 128 + 68).find(|&at| get_u32(&stray, at) == NOSTREAM).unwrap();
        put_u32(&mut stray, leftmost, 1000);
        let cf = CompoundFile::open(&stray).unwrap();
        assert!(cf.directory_complete());
        assert_eq!(found(&cf), streams);
    }
}
