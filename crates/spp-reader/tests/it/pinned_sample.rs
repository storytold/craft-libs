//! Pinned decode of the permitted "Medieval Cannon (free)" sample (see
//! `clean-room/README.md` §3). The sample bytes are never committed; the test
//! runs only when a file whose SHA-256 matches is named by `TC_IMPORT_CORPUS`
//! and skips otherwise. The pinned counts were reported for head `58079efa`
//! by MistrCech (PR issue comment 8004667336) and are re-checked here against
//! the public model and geometry APIs, so a regression in the decode shows
//! as a test failure instead of a silent change.

use crate::common;

use craft_spp_reader::decode::assbin::AssbinGeometry;
use craft_spp_reader::model::StackSummary;
use craft_spp_reader::project::{ProjectFile, paths};
use std::path::Path;

const SAMPLE_SHA256: &str = "be9312a10639ba84bcd8609cc45fe66c359a64dcd69b912d2e8f175d801c5003";
const SAMPLE_SIZE: u64 = 55_623_152;

fn sha256_hex(bytes: &[u8]) -> String {
    let mut state = [0x6a09e667u32, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let k: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be,
        0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa,
        0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85,
        0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3,
        0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f,
        0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut msg = bytes.to_vec();
    let bit_len = (bytes.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[i * 4], chunk[i * 4 + 1], chunk[i * 4 + 2], chunk[i * 4 + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h) =
            (state[0], state[1], state[2], state[3], state[4], state[5], state[6], state[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = h.wrapping_add(s1).wrapping_add(ch).wrapping_add(k[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
        state[5] = state[5].wrapping_add(f);
        state[6] = state[6].wrapping_add(g);
        state[7] = state[7].wrapping_add(h);
    }
    state.iter().map(|v| format!("{v:08x}")).collect()
}

fn pinned_sample(files: &[std::path::PathBuf]) -> Option<std::path::PathBuf> {
    for path in files {
        let Ok(meta) = std::fs::metadata(path) else { continue };
        if meta.len() != SAMPLE_SIZE {
            continue;
        }
        let Ok(bytes) = std::fs::read(path) else { continue };
        if sha256_hex(&bytes) == SAMPLE_SHA256 {
            return Some(path.clone());
        }
    }
    None
}

#[test]
#[ignore = "needs TC_IMPORT_CORPUS with the pinned Medieval Cannon sample"]
fn medieval_cannon_sample_decodes_to_the_pinned_result() {
    let Some(files) = common::files() else {
        eprintln!("{} not set; skipping", common::CORPUS_ENV);
        return;
    };
    let Some(path) = pinned_sample(&files) else {
        eprintln!("pinned sample (sha256 {SAMPLE_SHA256}) not in {TC_IMPORT_CORPUS}; skipping", TC_IMPORT_CORPUS = common::CORPUS_ENV);
        return;
    };
    let project = ProjectFile::open(Path::new(&path)).expect("pinned sample opens");
    let mesh = AssbinGeometry::parse(&project.read(paths::SCENE).expect("scene reads")).expect("scene decodes");
    assert_eq!(mesh.parts.len(), 1, "mesh parts");
    let triangles: usize = mesh.parts.iter().map(|p| p.triangles.len()).sum();
    assert_eq!(triangles, 50_298, "triangles");
    let (document, report) = project.model().expect("model builds");
    assert_eq!(document.format_version, 76, "document format version");
    assert_eq!(report.total(), 2_163, "objects total");
    assert_eq!(report.recognised(), 2_111, "objects recognised");
    assert_eq!(report.raw(), 0, "objects kept raw");
    assert_eq!(report.not_modelled(), 52, "objects not modelled");
    assert_eq!(document.texture_sets.len(), 1, "texture sets");
    let set = &document.texture_sets[0];
    assert_eq!(set.name, "None", "texture set name");
    assert_eq!(set.channels.len(), 4, "channels");
    let summary = StackSummary::of(&document);
    assert_eq!(summary.layers, 47, "layers");
    assert_eq!(summary.folders, 17, "folders");
    assert_eq!(summary.fill_layers, 30, "fill layers");
}
