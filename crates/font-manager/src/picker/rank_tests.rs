//! Family data trials that reach the ranking module's private helpers.

use std::sync::{Arc, mpsc};
use std::time::Duration;

use craft_font_catalog::{Limits, Os, Outlines, Source};
use craft_ui::testing::trial;

use super::{Catalog, two_technologies};
use crate::FontEnv;

/// Many faces of one font in two technologies, all with one PostScript name, are judged one font without comparing
/// every pair: a family file with hundreds of named instances in each technology must not stall a family data build.
#[trial]
fn copies_of_one_font_in_two_technologies_are_judged_without_comparing_every_pair() {
    let catalog = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    let inter = include_bytes!("../../../ui-contract/fonts/inter/Inter-Regular.ttf");
    let added = catalog.add_bytes(inter.to_vec(), Source::Bundled, &Limits::default());
    assert!(added.is_ok(), "bundled Inter loads: {added:?}");
    catalog.rescan();
    let face = catalog.faces().first().cloned();
    assert!(face.is_some(), "the Inter face is listed");
    let Some(face) = face else { return };
    assert!(face.postscript_name.is_some(), "the face has a PostScript name");
    // Comparing every pair would take some 2e10 name compares, minutes even in an optimized build.
    const EACH: usize = 150_000;
    let faces: Vec<_> = [Outlines::TrueType, Outlines::Cff]
        .into_iter()
        .flat_map(|outlines| {
            let mut copy = face.clone();
            copy.outlines = outlines;
            std::iter::repeat_n(copy, EACH)
        })
        .collect();
    let (done, answer) = mpsc::channel();
    std::thread::spawn(move || done.send(two_technologies(&faces)));
    let two = answer.recv_timeout(Duration::from_secs(60));
    assert_eq!(two, Ok(false), "the judgement finishes without walking every pair, and faces that share one PostScript name are one font");
}
