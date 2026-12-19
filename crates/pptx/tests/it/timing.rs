//! Transitions and animations, written and read back.

use std::sync::Arc;

use craft_pptx::anim::{ANIMATIONS, AnimStart, Animation, TRANSITIONS, TextBuild, Transition};
use craft_pptx::{Defaults, Plain, Presentation, Shape, ShapeId, Slide, SlideId, TextBody, Xfrm};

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

#[test]
fn a_delay_on_the_time_node_around_an_effect_holds_it_back() {
    let shape = Shape { id: ShapeId(4), ..Default::default() };
    let xml = br#"<p:timing xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:tnLst><p:par><p:cTn id="1" nodeType="tmRoot"><p:childTnLst><p:seq><p:cTn id="2" nodeType="mainSeq"><p:childTnLst><p:par><p:cTn id="3"><p:stCondLst><p:cond delay="indefinite"/></p:stCondLst><p:childTnLst><p:par><p:cTn id="4"><p:stCondLst><p:cond delay="1000"/></p:stCondLst><p:childTnLst><p:par><p:cTn id="5" presetID="10" presetClass="entr" nodeType="clickEffect"><p:stCondLst><p:cond delay="0"/></p:stCondLst><p:childTnLst><p:animEffect transition="in" filter="fade"><p:cBhvr><p:cTn id="6" dur="500"/><p:tgtEl><p:spTgt spid="4"/></p:tgtEl></p:cBhvr></p:animEffect></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:seq></p:childTnLst></p:cTn></p:par></p:tnLst></p:timing>"#;
    let anims = craft_pptx::anim::animations_from_timing(xml, &|id| Some(ShapeId(id)), &[shape], &mut |_| None);
    assert_eq!(anims.len(), 1, "{anims:?}");
    assert!(anims[0].delay_ms >= 1000, "{anims:?}");
}

#[test]
fn effects_starting_together_under_a_delayed_node_stay_together() {
    let shapes = [Shape { id: ShapeId(4), ..Default::default() }, Shape { id: ShapeId(5), ..Default::default() }];
    let effect = |id: u32, node: &str, spid: u32| {
        format!(
            r#"<p:par><p:cTn id="{id}" presetID="10" presetClass="entr" nodeType="{node}"><p:stCondLst><p:cond delay="0"/></p:stCondLst><p:childTnLst><p:animEffect transition="in" filter="fade"><p:cBhvr><p:cTn id="{}" dur="500"/><p:tgtEl><p:spTgt spid="{spid}"/></p:tgtEl></p:cBhvr></p:animEffect></p:childTnLst></p:cTn></p:par>"#,
            id + 10
        )
    };
    let xml = format!(
        r#"<p:timing xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:tnLst><p:par><p:cTn id="1" nodeType="tmRoot"><p:childTnLst><p:seq><p:cTn id="2" nodeType="mainSeq"><p:childTnLst><p:par><p:cTn id="3"><p:stCondLst><p:cond delay="indefinite"/></p:stCondLst><p:childTnLst><p:par><p:cTn id="4"><p:stCondLst><p:cond delay="1000"/></p:stCondLst><p:childTnLst>{}{}</p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:seq></p:childTnLst></p:cTn></p:par></p:tnLst></p:timing>"#,
        effect(5, "clickEffect", 4),
        effect(6, "withEffect", 5)
    );
    let anims = craft_pptx::anim::animations_from_timing(xml.as_bytes(), &|id| Some(ShapeId(id)), &shapes, &mut |_| None);
    assert_eq!(anims.len(), 2, "{anims:?}");
    // Both count from the click, so both wait out the node's delay.
    assert_eq!(anims[1].start, AnimStart::WithPrevious);
    assert_eq!(anims[0].delay_ms, anims[1].delay_ms, "{anims:?}");
}

/// A delay around a click's first effect holds it back without moving an After Previous effect
/// placed by its own node to start earlier than that effect ends: both play where the file says.
#[test]
fn a_delayed_first_effect_leaves_the_next_where_its_node_places_it() {
    let shapes = [Shape { id: ShapeId(4), ..Default::default() }, Shape { id: ShapeId(5), ..Default::default() }];
    let effect = |id: u32, delay: u32, node: &str, spid: u32| {
        format!(
            r#"<p:par><p:cTn id="{id}"><p:stCondLst><p:cond delay="{delay}"/></p:stCondLst><p:childTnLst><p:par><p:cTn id="{}" presetID="10" presetClass="entr" nodeType="{node}"><p:stCondLst><p:cond delay="0"/></p:stCondLst><p:childTnLst><p:animEffect transition="in" filter="fade"><p:cBhvr><p:cTn id="{}" dur="500"/><p:tgtEl><p:spTgt spid="{spid}"/></p:tgtEl></p:cBhvr></p:animEffect></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par>"#,
            id + 10,
            id + 20
        )
    };
    let xml = format!(
        r#"<p:timing xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:tnLst><p:par><p:cTn id="1" nodeType="tmRoot"><p:childTnLst><p:seq><p:cTn id="2" nodeType="mainSeq"><p:childTnLst><p:par><p:cTn id="3"><p:stCondLst><p:cond delay="indefinite"/></p:stCondLst><p:childTnLst>{}{}</p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:seq></p:childTnLst></p:cTn></p:par></p:tnLst></p:timing>"#,
        effect(5, 100, "clickEffect", 4),
        effect(6, 400, "afterEffect", 5)
    );
    let anims = craft_pptx::anim::animations_from_timing(xml.as_bytes(), &|id| Some(ShapeId(id)), &shapes, &mut |_| None);
    assert_eq!(anims.len(), 2, "{anims:?}");
    // Where each plays after the click, the flat way: after the previous end, or with its begin.
    let (mut begin, mut end, mut starts) = (0, 0, vec![]);
    for a in &anims {
        if a.start == AnimStart::AfterPrevious {
            begin = end;
        }
        starts.push(begin + a.delay_ms);
        end = end.max(begin + a.delay_ms + a.duration_ms);
    }
    assert!(starts[0] > 0, "the first is held back: {anims:?}");
    assert!(starts[1] < starts[0] + anims[0].duration_ms, "the second starts before the first ends: {anims:?}");
    assert_eq!(starts[1] - starts[0], 400 - 100, "as far apart as their nodes' delays: {anims:?}");
}

/// An effect's sound, on a whole-shape effect and on a paragraph build (where it plays with the
/// first paragraph), reads back as the same media.
#[test]
fn effect_sounds_survive_writing_and_reading() {
    let mut p = deck();
    let chime = p.add_media("chime.wav", "audio/wav", b"RIFF\x04\0\0\0WAVE".to_vec()).unwrap();
    let mut s = (*p.slides[0]).clone();
    s.transition = None;
    let shape = s.shapes[0].id;
    let fade = Animation { shape, effect: "fade".into(), duration_ms: 500, sound: Some(chime), ..Default::default() };
    s.animations = vec![
        fade.clone(),
        Animation { text_build: TextBuild::ByParagraph, start: AnimStart::AfterPrevious, ..fade.clone() },
        Animation { sound: None, ..fade },
    ];
    p.slides = vec![Arc::new(s)];
    let q = craft_pptx::import(&craft_pptx::export(&p, &Plain).unwrap(), &Plain).unwrap();
    let back = &q.slides[0].animations;
    assert_eq!(
        back.iter().map(|a| (a.text_build, a.sound.is_some())).collect::<Vec<_>>(),
        [(TextBuild::AsOne, true), (TextBuild::ByParagraph, true), (TextBuild::AsOne, false)]
    );
    assert_eq!(q.media(back[0].sound.unwrap()).unwrap().data, p.media(chime).unwrap().data);
}

/// A linked effect sound isn't written as an embedded one, which the slide couldn't resolve.
#[test]
fn a_linked_effect_sound_is_left_out() {
    let mut p = deck();
    let song = p.add_media("song.wav", "audio/wav", vec![]).unwrap();
    p.media.iter_mut().find(|m| m.id == song).unwrap().link = Some("file:///song.wav".into());
    let mut s = (*p.slides[0]).clone();
    s.transition = None;
    let shape = s.shapes[0].id;
    s.animations = vec![Animation { shape, effect: "fade".into(), duration_ms: 500, sound: Some(song), ..Default::default() }];
    p.slides = vec![Arc::new(s)];
    let bytes = craft_pptx::export(&p, &Plain).unwrap();
    let q = craft_pptx::import(&bytes, &Plain).unwrap();
    assert_eq!(q.slides[0].animations.len(), 1);
    assert_eq!(q.slides[0].animations[0].sound, None);
}

#[test]
fn an_after_previous_appear_keeps_its_delay() {
    // Appear is instant whatever its duration says, so the next step starts right after its delay.
    let mut p = deck();
    let shape = p.slides[0].shapes[0].id;
    let s = Arc::make_mut(&mut p.slides[0]);
    s.animations.clear();
    for (start, delay_ms) in [(AnimStart::OnClick, 0), (AnimStart::WithPrevious, 100), (AnimStart::AfterPrevious, 200)] {
        s.animations.push(Animation { shape, effect: "appear".into(), start, delay_ms, ..Default::default() });
    }
    let q = craft_pptx::import(&craft_pptx::export(&p, &Plain).unwrap(), &Plain).unwrap();
    let starts: Vec<_> = q.slides[0].animations.iter().map(|a| (a.start, a.delay_ms)).collect();
    assert_eq!(starts, [(AnimStart::OnClick, 0), (AnimStart::WithPrevious, 100), (AnimStart::AfterPrevious, 200)]);
}
