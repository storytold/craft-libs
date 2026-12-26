//! Transitions and animations, written and read back.

use std::sync::Arc;

use craft_pptx::anim::{ANIMATIONS, AnimStart, Animation, KeptSequence, TRANSITIONS, TextBuild, Transition};
use craft_pptx::{Defaults, Plain, Presentation, Shape, ShapeId, Slide, SlideId, TextBody, Xfrm};

use crate::common;

/// One slide per transition option, then one per animation option, each with a three-paragraph
/// box the animation targets.
fn deck() -> Presentation {
    let mut p = Presentation::default();
    let (m, last) = Plain.master(p.slide_size, 0);
    let layout = m.layouts[0].id;
    p.masters.push(Arc::new(m));
    p.next_id = last;
    let slide = |p: &mut Presentation, f: &mut dyn FnMut(&mut Slide, ShapeId)| {
        let id = SlideId(p.alloc_id().unwrap());
        let shape = ShapeId(p.alloc_id().unwrap());
        let mut s = Slide { id, layout, ..Default::default() };
        s.shapes.push(Shape {
            id: shape,
            xfrm: Some(Xfrm::new(10.0, 10.0, 200.0, 100.0)),
            text: Some(TextBody::from_text("One\nTwo\nThree")),
            ..Default::default()
        });
        f(&mut s, shape);
        p.slides.push(Arc::new(s));
    };
    // `none` is no transition at all, and reads back as such.
    for (kind, _, _, dur, opts) in TRANSITIONS.iter().filter(|t| t.0 != "none") {
        let opts: Vec<&str> = if opts.is_empty() { vec![""] } else { opts.to_vec() };
        for (i, o) in opts.iter().enumerate() {
            slide(&mut p, &mut |s, _| {
                s.transition = Some(Transition {
                    kind: kind.to_string(),
                    option: o.to_string(),
                    duration_ms: *dur,
                    advance_after_ms: (i % 2 == 1).then_some(3000),
                    ..Default::default()
                });
            });
        }
    }
    for (k, (effect, _, class, _, dur, opts)) in ANIMATIONS.iter().enumerate() {
        let opts: Vec<&str> = if opts.is_empty() { vec![""] } else { opts.to_vec() };
        for (i, o) in opts.iter().enumerate() {
            slide(&mut p, &mut |s, shape| {
                let start = [AnimStart::OnClick, AnimStart::WithPrevious, AnimStart::AfterPrevious][(k + i) % 3];
                let text_build = if (k + i) % 2 == 0 { TextBuild::AsOne } else { TextBuild::ByParagraph };
                s.animations.push(Animation {
                    shape,
                    class: *class,
                    effect: effect.to_string(),
                    option: o.to_string(),
                    start,
                    duration_ms: *dur,
                    text_build,
                    ..Default::default()
                });
            });
        }
    }
    p
}

#[test]
fn every_transition_and_animation_survives_writing_and_reading() {
    let p = deck();
    let q = craft_pptx::import(&craft_pptx::export(&p, &Plain).unwrap(), &Plain).unwrap();
    assert_eq!(q.slides.len(), p.slides.len());
    for (a, b) in p.slides.iter().zip(&q.slides) {
        let (ta, tb) = (a.transition.as_ref(), b.transition.as_ref());
        assert_eq!(ta.map(|t| (&t.kind, &t.option, t.advance_after_ms)), tb.map(|t| (&t.kind, &t.option, t.advance_after_ms)), "slide {}", a.id);
        assert_eq!(a.animations.len(), b.animations.len(), "slide {}", a.id);
        for (x, y) in a.animations.iter().zip(&b.animations) {
            // Effects and options are kept as far as PowerPoint's preset ids and subtypes tell
            // them apart (`circle` reads back as `shape`, `boxIn` as `circleIn`): compare the
            // preset.
            let preset = |a: &Animation| craft_pptx::anim::animation_info(&a.effect, a.class).map(|i| i.3);
            assert_eq!(
                (preset(x), x.class, x.start, x.text_build),
                (preset(y), y.class, y.start, y.text_build),
                "slide {}: {} / {}",
                a.id,
                x.effect,
                y.effect
            );
            assert_eq!(y.shape, b.shapes[0].id);
        }
    }
}

/// One slide with three named text boxes: a button, another button and content.
fn button_deck() -> Presentation {
    let mut p = common::deck();
    let shapes: Vec<_> = ["Button", "Other button", "Content"]
        .into_iter()
        .map(|name| Shape {
            id: ShapeId(p.alloc_id().unwrap()),
            name: name.into(),
            xfrm: Some(Xfrm::new(40.0, 40.0, 200.0, 100.0)),
            text: Some(TextBody::from_text("First\nSecond\nThird")),
            ..Default::default()
        })
        .collect();
    Arc::make_mut(&mut p.slides[0]).shapes = shapes;
    p
}

const SLIDE1: &str = "ppt/slides/slide1.xml";
const NS_P: &str = r#"xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main""#;

fn round(p: &Presentation) -> Presentation {
    common::import(&common::export(p))
}

fn slide_xml(p: &Presentation) -> String {
    common::part(&common::export(p), SLIDE1)
}

/// `p` saved, its first slide's XML passed through `f`, and read again.
fn reread_with_slide(p: &Presentation, f: impl Fn(String) -> String) -> Presentation {
    let edit = |name: &str, data: &[u8]| Some(if name == SLIDE1 { f(String::from_utf8(data.to_vec()).unwrap()).into_bytes() } else { data.to_vec() });
    common::import(&common::rewrite(&common::export(p), edit, &[]))
}

/// The id the saved slide gives the shape named `name`.
fn file_id(xml: &str, name: &str) -> u32 {
    let head = &xml[..xml.find(&format!(r#"name="{name}""#)).unwrap()];
    let id = &head[head.rfind(r#"id=""#).unwrap() + 4..];
    id[..id.find('"').unwrap()].parse().unwrap()
}

/// The id of the time node (`p:cTn`) whose start tag holds `marker`.
fn node_id(xml: &str, marker: &str) -> String {
    let head = &xml[..xml.find(marker).unwrap()];
    let id = &head[head.rfind(r#"<p:cTn id=""#).unwrap() + 11..];
    id[..id.find('"').unwrap()].to_string()
}

/// A sequence that starts at a media bookmark (`onMediaBookmark`) is not a click on the media
/// shape: it is kept verbatim, with its build entry, and a save writes it back with the slide's
/// shape ids and time-node ids of its own; once its shape is gone it is left out.
#[test]
fn a_media_bookmark_sequence_is_kept_and_written_back() {
    let mut p = button_deck();
    let ids: Vec<_> = p.slides[0].shapes.iter().map(|s| s.id).collect();
    let slide = Arc::make_mut(&mut p.slides[0]);
    slide.animations.push(Animation {
        shape: ids[2],
        trigger: Some(ids[0]),
        effect: "appear".into(),
        text_build: TextBuild::AsOne,
        ..Default::default()
    });
    slide.animations.push(Animation { shape: ids[1], effect: "fade".into(), ..Default::default() });
    assert_eq!(round(&p).slides[0].animations.len(), 2, "a click trigger still round-trips");
    let q = reread_with_slide(&p, |xml| xml.replace(r#"evt="onClick""#, r#"evt="onMediaBookmark""#));
    let s = &q.slides[0];
    assert_eq!(s.animations.len(), 1, "only the main sequence is modelled: {:?}", s.animations);
    assert_eq!(s.kept_sequences.len(), 1);
    assert_eq!(s.kept_sequences[0].builds.len(), 1, "its build entry is kept with it");
    let xml = slide_xml(&q);
    assert_eq!(xml.matches(r#"evt="onMediaBookmark""#).count(), 2, "start and next conditions: {xml}");
    let button = s.shapes.iter().find(|sh| sh.name == "Button").unwrap();
    assert!(xml.contains(&format!(r#"<p:spTgt spid="{}"/></p:tgtEl></p:cond>"#, file_id(&xml, "Button"))), "{xml}");
    assert_eq!(xml.matches(&format!(r#"<p:bldP spid="{}""#, file_id(&xml, "Content"))).count(), 1, "{xml}");
    let mut ctn_ids: Vec<&str> = xml.split("<p:cTn id=\"").skip(1).map(|t| &t[..t.find('"').unwrap()]).collect();
    let n = ctn_ids.len();
    ctn_ids.sort_unstable();
    ctn_ids.dedup();
    assert_eq!(ctn_ids.len(), n, "time-node ids are unique: {xml}");
    let again = round(&q);
    assert_eq!(again.slides[0].kept_sequences.len(), 1, "a second save keeps it too");
    assert_eq!(again.slides[0].animations.len(), 1);
    // One that plays a sound names a relationship of the old file: it is left out, not written
    // with an id the saved slide does not have.
    let snd = reread_with_slide(&q, |xml| {
        let with = xml.replacen(
            r#"evt="onMediaBookmark" delay="0">"#,
            r#"evt="onMediaBookmark" delay="0"><p:tgtEl><p:sndTgt r:embed="rId99" name="ding"/></p:tgtEl>"#,
            1,
        );
        assert_ne!(with, xml, "the sound was put in");
        with
    });
    assert!(snd.slides[0].kept_sequences.is_empty(), "{:?}", snd.slides[0].kept_sequences);
    // Without its trigger shape the sequence is left out rather than written dangling.
    let mut r = q.clone();
    Arc::make_mut(&mut r.slides[0]).shapes.retain(|sh| sh.id != button.id);
    assert!(!slide_xml(&r).contains("onMediaBookmark"));
}

/// A kept sequence on shapes whose model ids are not file ids (id 1 is reserved in the file), with
/// a `p:tn` reference and a build group on a shape that also has a modelled animation: the writer
/// maps the ids, renumbers the time nodes with the reference following, and gives the modelled
/// animation a group of its own.
#[test]
fn a_kept_sequence_is_written_with_file_ids_its_own_time_nodes_and_groups() {
    let mut p = button_deck();
    let slide = Arc::make_mut(&mut p.slides[0]);
    slide.shapes[0].id = ShapeId(1);
    let (button, content) = (slide.shapes[0].id, slide.shapes[2].id);
    slide.animations.push(Animation { shape: content, effect: "fade".into(), text_build: TextBuild::AsOne, ..Default::default() });
    slide.kept_sequences.push(KeptSequence {
        xml: format!(
            r#"<p:seq {NS_P} concurrent="1" nextAc="seek"><p:cTn id="7" restart="whenNotActive" fill="hold" evtFilter="cancelBubble" nodeType="interactiveSeq"><p:stCondLst><p:cond evt="onMediaBookmark" delay="0"><p:tgtEl><p:spTgt spid="{b}"/></p:tgtEl></p:cond></p:stCondLst><p:childTnLst><p:par><p:cTn id="8" fill="hold"><p:stCondLst><p:cond delay="0"><p:tn val="7"/></p:cond></p:stCondLst><p:childTnLst><p:par><p:cTn id="9" presetID="1" presetClass="entr" presetSubtype="0" fill="hold" grpId="0" nodeType="clickEffect"><p:stCondLst><p:cond delay="0"/></p:stCondLst><p:childTnLst><p:set><p:cBhvr><p:cTn id="10" dur="1" fill="hold"/><p:tgtEl><p:spTgt spid="{c}"/></p:tgtEl><p:attrNameLst><p:attrName>style.visibility</p:attrName></p:attrNameLst></p:cBhvr><p:to><p:strVal val="visible"/></p:to></p:set></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn><p:nextCondLst><p:cond evt="onMediaBookmark" delay="0"><p:tgtEl><p:spTgt spid="{b}"/></p:tgtEl></p:cond></p:nextCondLst></p:seq>"#,
            b = button.0,
            c = content.0
        ),
        builds: vec![format!(r#"<p:bldP spid="{}" grpId="0" animBg="1" {NS_P}/>"#, content.0)],
    });
    let xml = slide_xml(&p);
    let b = file_id(&xml, "Button");
    assert_ne!(b, 1, "model id 1 is not a file id");
    assert_eq!(xml.matches(&format!(r#"<p:spTgt spid="{b}"/></p:tgtEl></p:cond>"#)).count(), 2, "{xml}");
    // The kept sequence's root node and the `p:tn` naming it carry the same new id.
    let root = node_id(&xml, r#"nodeType="interactiveSeq""#);
    assert_ne!(root, "7", "renumbered after the main sequence");
    assert!(xml.contains(&format!(r#"<p:tn val="{root}"/>"#)), "{xml}");
    // Content's kept build keeps group 0; its modelled fade takes another group.
    let c = file_id(&xml, "Content");
    assert_eq!(xml.matches(&format!(r#"<p:bldP spid="{c}" grpId="0""#)).count(), 1, "{xml}");
    assert_eq!(xml.matches(&format!(r#"<p:bldP spid="{c}" grpId="1""#)).count(), 1, "{xml}");
    let back = round(&p);
    assert_eq!(back.slides[0].kept_sequences.len(), 1);
    assert_eq!(back.slides[0].animations.len(), 1);
    // A second kept sequence carrying the same build entry: the entry is written once, and stays
    // one through another save.
    let slide = Arc::make_mut(&mut p.slides[0]);
    let twin = slide.kept_sequences[0].clone();
    slide.kept_sequences.push(twin);
    let xml = slide_xml(&p);
    assert_eq!(xml.matches(&format!(r#"<p:bldP spid="{c}" grpId="0""#)).count(), 1, "{xml}");
    assert_eq!(slide_xml(&round(&p)).matches(r#"grpId="0" animBg="1""#).count(), 1);
}

/// A condition in one kept sequence may name a node in another kept sequence: the reference
/// follows that node's new id. One naming a node that is not kept (the main sequence, written
/// anew) would point at another node, so that sequence is left out.
#[test]
fn a_kept_reference_into_another_kept_sequence_follows_it_and_a_dangling_one_is_left_out() {
    let mut p = button_deck();
    let button = p.slides[0].shapes[0].id.0;
    let content = p.slides[0].shapes[2].id.0;
    let seq = |root: u32, node: u32, marker: u32, cond: &str| KeptSequence {
        xml: format!(
            r#"<p:seq {NS_P} concurrent="1"><p:cTn id="{root}" nodeType="interactiveSeq"><p:stCondLst><p:cond evt="onMediaBookmark" delay="0"><p:tgtEl><p:spTgt spid="{button}"/></p:tgtEl></p:cond></p:stCondLst><p:childTnLst><p:par><p:cTn id="{node}" presetID="{marker}" fill="hold">{cond}</p:cTn></p:par></p:childTnLst></p:cTn></p:seq>"#
        ),
        builds: vec![],
    };
    let slide = Arc::make_mut(&mut p.slides[0]);
    slide.kept_sequences.push(seq(7, 8, 11, ""));
    slide.kept_sequences.push(seq(20, 21, 22, r#"<p:stCondLst><p:cond evt="onEnd" delay="0"><p:tn val="8"/></p:cond></p:stCondLst>"#));
    let mut dangling = seq(30, 31, 33, r#"<p:stCondLst><p:cond evt="onEnd" delay="0"><p:tn val="2"/></p:cond></p:stCondLst>"#);
    dangling.builds.push(format!(r#"<p:bldP spid="{content}" grpId="7" animBg="1" {NS_P}/>"#));
    slide.kept_sequences.push(dangling);
    // One naming a node of the left-out sequence depends on it and goes too.
    let mut dependent = seq(40, 41, 44, r#"<p:stCondLst><p:cond evt="onEnd" delay="0"><p:tn val="31"/></p:cond></p:stCondLst>"#);
    dependent.builds.push(format!(r#"<p:bldP spid="{content}" grpId="8" animBg="1" {NS_P}/>"#));
    slide.kept_sequences.push(dependent);
    let xml = slide_xml(&p);
    let target = node_id(&xml, r#"presetID="11""#);
    assert_ne!(target, "8", "renumbered");
    assert!(xml.contains(&format!(r#"<p:tn val="{target}"/>"#)), "the reference follows the node: {xml}");
    assert!(xml.contains(r#"presetID="22""#), "{xml}");
    assert!(!xml.contains(r#"presetID="33""#), "the dangling sequence is left out: {xml}");
    assert!(!xml.contains(r#"grpId="7""#), "and its build entry with it: {xml}");
    assert!(!xml.contains(r#"presetID="44""#), "a sequence depending on it goes too: {xml}");
    assert!(!xml.contains(r#"grpId="8""#), "with its build entry: {xml}");
    assert_eq!(round(&p).slides[0].kept_sequences.len(), 2);
}

/// A kept build at the top of the group range leaves no group for a modelled animation on the same
/// shape: the animation is left out rather than share the kept build's group, and saving does not
/// overflow.
#[test]
fn a_kept_build_group_at_the_top_of_the_range_is_not_shared() {
    let mut p = button_deck();
    let slide = Arc::make_mut(&mut p.slides[0]);
    let content = slide.shapes[2].id;
    slide.animations.push(Animation { shape: content, effect: "fade".into(), text_build: TextBuild::AsOne, ..Default::default() });
    slide.kept_sequences.push(KeptSequence {
        xml: format!(r#"<p:seq {NS_P} concurrent="1"><p:cTn id="7" nodeType="interactiveSeq"/></p:seq>"#),
        builds: vec![format!(r#"<p:bldP spid="{}" grpId="4294967295" animBg="1" {NS_P}/>"#, content.0)],
    });
    let xml = slide_xml(&p);
    assert_eq!(xml.matches(r#"grpId="4294967295""#).count(), 1, "only the kept build has that group: {xml}");
    assert!(!xml.contains(r#"grpId="0""#), "{xml}");
    // A kept build one below the top leaves the last group free: the animation takes it.
    let slide = Arc::make_mut(&mut p.slides[0]);
    slide.kept_sequences[0].builds = vec![format!(r#"<p:bldP spid="{}" grpId="4294967294" animBg="1" {NS_P}/>"#, content.0)];
    let xml = slide_xml(&p);
    assert_eq!(xml.matches(r#"grpId="4294967294""#).count(), 1, "the kept build keeps its group: {xml}");
    assert!(
        xml.contains(r#"<p:bldP spid="#) && xml.matches(r#"grpId="4294967295""#).count() == 2,
        "the animation and its build entry take the last group: {xml}"
    );
    assert_eq!(round(&p).slides[0].animations.len(), 1, "and it is read back");
}

/// A prefix the file binds on `p:timing`, not on the slide root, stays bound in a kept sequence
/// and its build entry once they are saved on their own.
#[test]
fn a_prefix_bound_on_the_timing_element_stays_bound_in_a_kept_sequence() {
    let mut p = button_deck();
    let ids: Vec<_> = p.slides[0].shapes.iter().map(|s| s.id).collect();
    Arc::make_mut(&mut p.slides[0]).animations.push(Animation {
        shape: ids[2],
        trigger: Some(ids[0]),
        effect: "appear".into(),
        text_build: TextBuild::AsOne,
        ..Default::default()
    });
    let q = reread_with_slide(&p, |xml| {
        assert!(!xml.contains("xmlns:zz="), "the prefix is not bound on the root");
        assert!(xml.contains("<p:timing>") && xml.contains("<p:bldP "), "{xml}");
        xml.replace(r#"evt="onClick""#, r#"evt="onMediaBookmark""#)
            .replace("<p:timing>", r#"<p:timing xmlns:zz="urn:craft-test">"#)
            .replacen(r#"nodeType="interactiveSeq""#, r#"nodeType="interactiveSeq" zz:mark="1""#, 1)
            .replacen("<p:bldP ", r#"<p:bldP zz:mark="2" "#, 1)
    });
    let k = &q.slides[0].kept_sequences;
    assert_eq!(k.len(), 1, "{k:?}");
    assert!(k[0].xml.contains(r#"zz:mark="1""#) && k[0].xml.contains(r#"xmlns:zz="urn:craft-test""#), "{}", k[0].xml);
    assert_eq!(k[0].builds.len(), 1);
    assert!(k[0].builds[0].contains(r#"xmlns:zz="urn:craft-test""#), "{}", k[0].builds[0]);
    // The saved slide is well-formed with every prefix it uses bound, and reads again.
    let saved = common::export(&q);
    common::assert_prefixes_bound(SLIDE1, &common::bytes_of(&saved, SLIDE1));
    assert_eq!(common::import(&saved).slides[0].kept_sequences.len(), 1);
}

/// A deck whose Content box appears when a media bookmark on Button is reached, as saved XML
/// edits make it: the writer only knows click triggers.
fn bookmark_deck() -> Presentation {
    let mut p = button_deck();
    let ids: Vec<_> = p.slides[0].shapes.iter().map(|s| s.id).collect();
    Arc::make_mut(&mut p.slides[0]).animations.push(Animation {
        shape: ids[2],
        trigger: Some(ids[0]),
        effect: "appear".into(),
        text_build: TextBuild::AsOne,
        ..Default::default()
    });
    p
}

fn bookmarked(xml: String) -> String {
    let out = xml.replace(r#"evt="onClick""#, r#"evt="onMediaBookmark""#);
    assert_ne!(out, xml, "the trigger was changed");
    out
}

/// Only a sequence in the slide's main list is kept. One nested deeper is not, so it is still read
/// as the effects it holds rather than dropped.
#[test]
fn a_bookmark_sequence_outside_the_main_list_is_still_read() {
    let q = reread_with_slide(&bookmark_deck(), |xml| {
        let xml = bookmarked(xml);
        let (from, to) = (xml.find("<p:seq ").unwrap(), xml.find("</p:seq>").unwrap() + "</p:seq>".len());
        format!(r#"{}<p:par><p:cTn id="900" fill="hold"><p:childTnLst>{}</p:childTnLst></p:cTn></p:par>{}"#, &xml[..from], &xml[from..to], &xml[to..])
    });
    let s = &q.slides[0];
    assert!(s.kept_sequences.is_empty(), "{:?}", s.kept_sequences);
    assert_eq!(s.animations.len(), 1, "its effect is read, not lost: {:?}", s.animations);
}

/// A build entry belongs to an effect by shape and group number, however the number is spelt.
#[test]
fn a_kept_build_entry_matches_its_group_by_number() {
    let q = reread_with_slide(&bookmark_deck(), |xml| {
        let xml = bookmarked(xml);
        let out = xml.replacen(r#"grpId="0" animBg"#, r#"grpId="00" animBg"#, 1).replacen(r#"grpId="0" build"#, r#"grpId="00" build"#, 1);
        assert_ne!(out, xml, "the build entry's group was respelt");
        out
    });
    assert_eq!(q.slides[0].kept_sequences.len(), 1);
    assert_eq!(q.slides[0].kept_sequences[0].builds.len(), 1, "{:?}", q.slides[0].kept_sequences);
}

/// An effect whose behaviours act on two shapes keeps the build entry of each.
#[test]
fn a_kept_effect_on_two_shapes_keeps_both_build_entries() {
    let p = bookmark_deck();
    let q = reread_with_slide(&p, |xml| {
        let other = file_id(&xml, "Other button");
        let xml = bookmarked(xml);
        let set = format!(
            r#"<p:set><p:cBhvr><p:cTn id="901" dur="1" fill="hold"/><p:tgtEl><p:spTgt spid="{other}"/></p:tgtEl><p:attrNameLst><p:attrName>style.visibility</p:attrName></p:attrNameLst></p:cBhvr><p:to><p:strVal val="visible"/></p:to></p:set>"#
        );
        let out = xml.replacen("</p:set>", &format!("</p:set>{set}"), 1).replacen(
            "</p:bldLst>",
            &format!(r#"<p:bldP spid="{other}" grpId="0" animBg="1"/></p:bldLst>"#),
            1,
        );
        assert_eq!(out.matches("<p:bldP ").count(), xml.matches("<p:bldP ").count() + 1, "the second build entry was put in");
        out
    });
    assert_eq!(q.slides[0].kept_sequences.len(), 1);
    assert_eq!(q.slides[0].kept_sequences[0].builds.len(), 2, "{:?}", q.slides[0].kept_sequences[0].builds);
}

/// Each kept sequence carries its own copy of a build entry it shares with others, so the copies
/// are bounded in total: a file cannot make the reader hold many times its own size.
#[test]
fn kept_build_entries_are_bounded_in_total() {
    let copies = 100;
    let q = reread_with_slide(&bookmark_deck(), |xml| {
        let xml = bookmarked(xml);
        let (from, to) = (xml.find("<p:seq ").unwrap(), xml.find("</p:seq>").unwrap() + "</p:seq>".len());
        let seqs = xml[from..to].repeat(copies);
        let xml = format!("{}{}{}", &xml[..from], seqs, &xml[to..]);
        let big = format!(r#"<p:bldP name="{}" "#, "x".repeat(200_000));
        let out = xml.replacen("<p:bldP ", &big, 1);
        assert_ne!(out, xml, "the build entry was made large");
        out
    });
    let kept = &q.slides[0].kept_sequences;
    let held: usize = kept.iter().flat_map(|k| &k.builds).map(String::len).sum();
    assert!(!kept.is_empty() && kept.len() < copies, "{} kept", kept.len());
    assert!(held <= craft_pptx::MAX_KEPT_BUILD_BYTES, "{held} bytes of build entries kept");
}

/// Sequences that start on a click do not use up the room for kept ones: a bookmark sequence after
/// a thousand of them is still kept. One more than a slide keeps is left out, not read as clicks.
#[test]
fn a_bookmark_sequence_after_many_others_is_not_read_as_clicks() {
    let many = |clicks: usize, bookmarks: usize| {
        reread_with_slide(&bookmark_deck(), |xml| {
            let (from, to) = (xml.find("<p:seq ").unwrap(), xml.find("</p:seq>").unwrap() + "</p:seq>".len());
            let seq = &xml[from..to];
            format!("{}{}{}{}", &xml[..from], seq.repeat(clicks), bookmarked(seq.to_string()).repeat(bookmarks), &xml[to..])
        })
    };
    let q = many(1000, 1);
    assert_eq!(q.slides[0].kept_sequences.len(), 1, "the bookmark sequence is kept");
    assert_eq!(q.slides[0].animations.len(), many(1000, 0).slides[0].animations.len(), "and adds no click effect");
    let q = many(0, 1001);
    assert!(q.slides[0].animations.is_empty(), "none is read as clicks: {:?}", q.slides[0].animations);
    let kept = q.slides[0].kept_sequences.len();
    assert!(kept > 0 && kept < 1001, "{kept} kept");
}

/// A kept sequence with a time node whose id is not a number cannot be renumbered: it is left out,
/// so the nodes after that one do not keep ids the saved slide's own nodes also have.
#[test]
fn a_kept_sequence_with_a_time_node_id_that_is_not_a_number_is_left_out() {
    let mut p = button_deck();
    let slide = Arc::make_mut(&mut p.slides[0]);
    let (button, content) = (slide.shapes[0].id, slide.shapes[2].id);
    slide.animations.push(Animation { shape: content, effect: "fade".into(), ..Default::default() });
    let seq = |root: &str, marker: u32| KeptSequence {
        xml: format!(
            r#"<p:seq {NS_P} concurrent="1"><p:cTn id="{root}" nodeType="interactiveSeq"><p:stCondLst><p:cond evt="onMediaBookmark" delay="0"><p:tgtEl><p:spTgt spid="{b}"/></p:tgtEl></p:cond></p:stCondLst><p:childTnLst><p:par><p:cTn id="1" presetID="{marker}" fill="hold"/></p:par><p:par><p:cTn id="2" fill="hold"/></p:par></p:childTnLst></p:cTn></p:seq>"#,
            b = button.0
        ),
        builds: vec![],
    };
    slide.kept_sequences.push(seq("first", 71));
    slide.kept_sequences.push(seq("7", 72));
    let xml = slide_xml(&p);
    assert!(!xml.contains(r#"presetID="71""#), "the sequence that cannot be renumbered is left out: {xml}");
    assert!(xml.contains(r#"presetID="72""#), "the other is written: {xml}");
    let mut ctn: Vec<&str> = xml.split("<p:cTn id=\"").skip(1).map(|t| &t[..t.find('"').unwrap()]).collect();
    let n = ctn.len();
    ctn.sort_unstable();
    ctn.dedup();
    assert_eq!(ctn.len(), n, "time-node ids are unique: {xml}");
}

/// Sequences left out because the build entry they share no longer fits do not take a later
/// sequence with them: one whose own entry still fits is kept, with that entry.
#[test]
fn a_sequence_after_those_left_out_for_a_shared_build_entry_is_still_kept() {
    let mut p = bookmark_deck();
    let ids: Vec<_> = p.slides[0].shapes.iter().map(|s| s.id).collect();
    Arc::make_mut(&mut p.slides[0]).animations.push(Animation {
        shape: ids[1],
        trigger: Some(ids[2]),
        effect: "appear".into(),
        text_build: TextBuild::AsOne,
        ..Default::default()
    });
    let copies = 100;
    let q = reread_with_slide(&p, |xml| {
        let (content, other) = (file_id(&xml, "Content"), file_id(&xml, "Other button"));
        let xml = bookmarked(xml);
        // The sequence that shows Content, many times over, all sharing its large build entry.
        let on_other = format!(r#"<p:spTgt spid="{other}"/>"#);
        let from =
            xml.match_indices("<p:seq ").map(|(i, _)| i).find(|&i| !xml[i..i + xml[i..].find("</p:seq>").unwrap()].contains(&on_other)).unwrap();
        let to = from + xml[from..].find("</p:seq>").unwrap() + "</p:seq>".len();
        let xml = format!("{}{}{}", &xml[..from], xml[from..to].repeat(copies), &xml[from..]);
        let entry = format!(r#"<p:bldP spid="{content}" "#);
        let out = xml.replacen(&entry, &format!(r#"<p:bldP name="{}" spid="{content}" "#, "x".repeat(200_000)), 1);
        assert_ne!(out, xml, "the shared build entry was made large");
        out
    });
    let kept = &q.slides[0].kept_sequences;
    let (large, small): (Vec<_>, Vec<_>) = kept.iter().partition(|k| k.builds.iter().any(|b| b.len() > 100_000));
    assert!(!large.is_empty() && large.len() <= copies, "{} of the {} sharing the large entry are kept", large.len(), copies + 1);
    assert_eq!(small.len(), 1, "the sequence with a small entry of its own is kept");
    assert_eq!(small[0].builds.len(), 1, "with that entry: {:?}", small[0].builds);
    let held: usize = kept.iter().flat_map(|k| &k.builds).map(String::len).sum();
    assert!(held <= craft_pptx::MAX_KEPT_BUILD_BYTES, "{held} bytes of build entries kept");
}
