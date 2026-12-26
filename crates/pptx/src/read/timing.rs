//! Slide transitions (`p:transition`) and animations (`p:timing`).

use crate::anim::{AnimClass, AnimStart, Animation, BuildRole, KeptSequence, TextBuild, Transition, build_filled, paragraph_build_roles};
use crate::{Shape, ShapeKind, TextBody, find_shape, find_shape_mut};

use super::shapes::IdCtx;
use super::{Imp, Part, Src, dml, has_rel_refs};
use crate::maps;
use crate::package::map_attr;
use craft_xml::{El, Local, value};

fn ms_attr(e: &El, name: &str) -> Option<u32> {
    let v = e.attr_local(name)?.trim();
    if v == "indefinite" {
        return None;
    }
    v.parse::<f64>().ok().filter(|v| v.is_finite()).map(|v| v.clamp(0.0, 86_400_000.0) as u32)
}

pub fn transition(imp: &mut Imp, part: &Part, t: &El) -> Option<Transition> {
    let effect = t.elements().find(|e| !matches!(e.local(), "sndAc" | "extLst"));
    let mut tr = Transition {
        advance_on_click: t.attr_local("advClick").and_then(value::to_bool).unwrap_or(true),
        advance_after_ms: ms_attr(t, "advTm"),
        ..Default::default()
    };
    match effect.and_then(maps::transition_from_xml) {
        Some((k, o)) => {
            tr.kind = k;
            tr.option = o;
        }
        None => match effect {
            Some(e) => {
                tr.kind = e.local().to_string();
                tr.raw = Some(part.keep(t));
            }
            None => tr.kind = "none".into(),
        },
    }
    let default_dur = crate::anim::TRANSITIONS.iter().find(|x| x.0 == tr.kind).map(|x| x.3).unwrap_or(1000);
    // `spd` defaults to "fast" in the schema; PowerPoint omits both attributes for 0.5 s.
    tr.duration_ms = ms_attr(t, "dur").unwrap_or(match t.attr_local("spd") {
        Some("med") => 750,
        Some("slow") => default_dur.max(1000),
        _ => 500,
    });
    if let Some(snd) = t.path(&[Local("sndAc"), Local("stSnd"), Local("snd")]) {
        tr.sound = dml::media_ref(&mut Src(imp, part), snd);
        tr.sound_loop = t.path(&[Local("sndAc"), Local("stSnd")]).and_then(|s| s.attr_local("loop")).is_some_and(|v| v == "1" || v == "true");
    }
    tr.stop_sound = t.path(&[Local("sndAc"), Local("endSnd")]).is_some();
    if tr.kind == "none" && tr.advance_on_click && tr.advance_after_ms.is_none() && tr.sound.is_none() && !tr.stop_sound {
        return None;
    }
    Some(tr)
}

/// Whether an interactive sequence starts at something other than a click on a shape.
fn other_start(ctn: &El) -> bool {
    ctn.child(Local("stCondLst")).is_some_and(|l| l.children(Local("cond")).any(|c| c.attr_local("evt").is_some_and(|evt| evt != "onClick")))
}

/// The interactive sequences that are not modelled: those in the slide's main list that start at
/// something other than a click. [`kept_sequences`] keeps them, up to [`MAX_KEPT_SEQUENCES`]; one
/// past that is left out, not read as clicks. One anywhere else is read as the effects it holds,
/// as every sequence was before any were kept.
fn kept_candidates(timing: &El) -> Vec<&El> {
    let Some(list) = timing.path(&[Local("tnLst"), Local("par"), Local("cTn"), Local("childTnLst")]) else { return vec![] };
    list.children(Local("seq"))
        .filter(|seq| seq.child(Local("cTn")).is_some_and(|c| c.attr_local("nodeType") == Some("interactiveSeq") && other_start(c)))
        .collect()
}

/// The most sequences one slide keeps verbatim.
const MAX_KEPT_SEQUENCES: usize = 1000;

/// The shape and group (`grpId`) pairs of a sequence's effects, which name their `p:bldLst`
/// entries. An effect's behaviours can act on several shapes; those of an effect nested in it,
/// with a group of its own, are that effect's.
fn build_groups(seq: &El) -> std::collections::HashSet<(u32, u32)> {
    let mut out = std::collections::HashSet::new();
    for effect in seq.find_all(Local("cTn")) {
        let Some(group) = effect.attr_u32("grpId") else { continue };
        let mut open: Vec<&El> = effect.elements().collect();
        while let Some(e) = open.pop() {
            if e.is(Local("cTn")) && e.has_attr("grpId") {
                continue;
            }
            if e.is(Local("spTgt"))
                && let Some(spid) = e.attr_u32("spid")
            {
                out.insert((spid, group));
            }
            open.extend(e.elements());
        }
    }
    out
}

/// A `p:bldLst` entry as kept sequences carry it.
enum KeptBuild {
    /// Not looked at yet.
    Unread,
    /// With model shape ids, as written into every sequence that has it.
    Xml(String),
    /// Left out with the sequence it was read for: only its size is remembered, so a sequence
    /// it cannot fit in is left out without the entry being read again.
    Sized(usize),
    /// Names a shape the slide does not have: no sequence carries it.
    NoShape,
}

/// The slide's `p:bldLst` entries, each read once however many kept sequences share it.
struct KeptBuilds<'a> {
    entries: Vec<(&'a El, KeptBuild, Option<bool>)>,
    /// The entries of each shape and group (`grpId`), by position.
    by_group: std::collections::HashMap<(u32, u32), Vec<usize>>,
}

impl<'a> KeptBuilds<'a> {
    fn new(timing: &'a El) -> Self {
        let entries: Vec<_> = timing.child(Local("bldLst")).into_iter().flat_map(|b| b.elements()).map(|b| (b, KeptBuild::Unread, None)).collect();
        let mut by_group: std::collections::HashMap<_, Vec<usize>> = Default::default();
        for (i, (b, ..)) in entries.iter().enumerate() {
            if let Some(pair) = b.attr_u32("spid").zip(b.attr_u32("grpId")) {
                by_group.entry(pair).or_default().push(i);
            }
        }
        KeptBuilds { entries, by_group }
    }

    /// The entries of a sequence's effects, in file order: the same shape and group as one of them.
    fn of(&self, seq: &El) -> Vec<usize> {
        let mut of: Vec<usize> = build_groups(seq).iter().filter_map(|g| self.by_group.get(g)).flatten().copied().collect();
        of.sort_unstable();
        of
    }

    fn has_rel_refs(&mut self, i: usize) -> bool {
        let (el, _, rel) = &mut self.entries[i];
        *rel.get_or_insert_with(|| has_rel_refs(el))
    }

    /// The size of entry `i` as far as it is known.
    fn known_len(&self, i: usize) -> usize {
        match &self.entries[i].1 {
            KeptBuild::Xml(xml) => xml.len(),
            KeptBuild::Sized(len) => *len,
            KeptBuild::Unread | KeptBuild::NoShape => 0,
        }
    }
}

/// The slide's interactive sequences that start at something other than a click, such as a media
/// bookmark (`onMediaBookmark`). The model has no trigger for them, so each is kept verbatim with
/// its `p:bldLst` entries and its shape ids turned into model ids, for the writer to put back.
/// One naming a shape the slide does not have is left out, and so is one whose build entries no
/// longer fit [`super::MAX_KEPT_BUILD_BYTES`] or that comes after [`MAX_KEPT_SEQUENCES`] kept ones.
pub fn kept_sequences(imp: &mut Imp, part: &Part, ctx: &IdCtx, timing: &El) -> Vec<KeptSequence> {
    let mut out = vec![];
    let candidates = kept_candidates(timing);
    if candidates.is_empty() {
        return out;
    }
    let mut builds = KeptBuilds::new(timing);
    for seq in candidates {
        if out.len() >= MAX_KEPT_SEQUENCES {
            imp.warn(format!("animation sequences were left out: a slide keeps at most {MAX_KEPT_SEQUENCES} that do not start on a click"));
            break;
        }
        let mut to_model = |id: u32| ctx.lookup(id).map(|s| s.0);
        let mut el = seq.clone();
        if !map_attr(&mut el, None, "spid", &mut to_model) {
            log::warn!("pptx: an animation sequence naming a missing shape was left out");
            continue;
        }
        let of = builds.of(seq);
        // Written back verbatim, it cannot carry a relationship id (a sound's `r:embed`): the
        // slide's relationships are rebuilt on save and would not hold it.
        if has_rel_refs(seq) || of.iter().any(|&i| builds.has_rel_refs(i)) {
            log::warn!("pptx: an animation sequence with a sound or other linked part was left out");
            continue;
        }
        // Sequences that share an entry each carry a copy of it, so the copies are budgeted.
        let held = imp.kept_build_bytes;
        let fits = |bytes: usize| held.checked_add(bytes).filter(|t| *t <= super::MAX_KEPT_BUILD_BYTES);
        // Keeping a fragment spends the part's namespace budget; a sequence that is then left out
        // gives back what its build entries spent, so later sequences still get their declarations.
        let ns_budget = part.ns_budget.get();
        // An entry is read once and shared; one already known not to fit is not read again, so a
        // large entry that many sequences name costs its size once, not once for each of them.
        let mut read = vec![];
        if fits(of.iter().map(|&i| builds.known_len(i)).sum()).is_some() {
            for &i in &of {
                let (b, kept, _) = &mut builds.entries[i];
                if matches!(kept, KeptBuild::Unread | KeptBuild::Sized(_)) {
                    let mut b = b.clone();
                    *kept = if map_attr(&mut b, None, "spid", &mut to_model) { KeptBuild::Xml(part.keep_inner(&b)) } else { KeptBuild::NoShape };
                    read.push(i);
                }
            }
        }
        let Some(total) = fits(of.iter().map(|&i| builds.known_len(i)).sum()) else {
            if !imp.kept_builds_capped {
                imp.kept_builds_capped = true;
                imp.warn("animation sequences were left out: their build entries are too large to keep".into());
            }
            for i in read {
                let len = builds.known_len(i);
                if let KeptBuild::Xml(_) = builds.entries[i].1 {
                    builds.entries[i].1 = KeptBuild::Sized(len);
                }
            }
            part.ns_budget.set(ns_budget);
            continue;
        };
        imp.kept_build_bytes = total;
        let carried = of
            .iter()
            .filter_map(|&i| match &builds.entries[i].1 {
                KeptBuild::Xml(xml) => Some(xml.clone()),
                _ => None,
            })
            .collect();
        out.push(KeptSequence { xml: part.keep_inner(&el), builds: carried });
    }
    out
}

struct Found<'a> {
    ctn: &'a El,
    trigger: Option<u32>,
    /// Click group the effect sits in: a new one starts at every time node whose start is `indefinite`.
    group: usize,
    /// Sum of the start delays of the time nodes between the click group and the effect, in ms.
    offset: u32,
}

/// Where `collect` is in the time tree: the click group and the delay accumulated inside it.
#[derive(Clone, Copy)]
struct At {
    trigger: Option<u32>,
    group: usize,
    offset: u32,
}

fn collect<'a>(e: &'a El, at: At, kept: &std::collections::HashSet<*const El>, groups: &mut usize, out: &mut Vec<Found<'a>>, depth: usize) {
    if depth > 64 || out.len() > 10_000 {
        return;
    }
    for c in e.elements() {
        if c.is(Local("cTn")) && c.attr_local("presetClass").is_some() {
            out.push(Found { ctn: c, trigger: at.trigger, group: at.group, offset: at.offset });
            continue;
        }
        let mut at = at;
        if c.is(Local("seq"))
            && let Some(ctn) = c.child(Local("cTn"))
            && ctn.attr_local("nodeType") == Some("interactiveSeq")
        {
            // Only a click starts a button sequence the model has. A media bookmark
            // (`onMediaBookmark`) or other start in the main list is kept verbatim instead
            // ([`kept_sequences`]), not read as clicks on the media shape.
            if kept.contains(&std::ptr::from_ref(c)) {
                continue;
            }
            at.trigger = ctn
                .path(&[Local("stCondLst"), Local("cond"), Local("tgtEl"), Local("spTgt")])
                .and_then(|s| s.attr_local("spid").and_then(value::to_u32_lossy));
        }
        if c.is(Local("cTn"))
            && let Some(cond) = c.path(&[Local("stCondLst"), Local("cond")])
        {
            if cond.attr_local("delay").map(str::trim) == Some("indefinite") {
                *groups += 1;
                at.group = *groups;
                at.offset = 0;
            } else {
                at.offset = at.offset.saturating_add(ms_attr(cond, "delay").unwrap_or(0));
            }
        }
        collect(c, at, kept, groups, out, depth + 1);
    }
}

/// How long an effect holds back an After Previous one, as the show timeline counts it.
fn span_ms(a: &Animation) -> u32 {
    let iterations = if a.repeat == u32::MAX || a.repeat <= 1 { 1 } else { a.repeat.min(1_000) };
    a.duration_ms.saturating_mul(if a.auto_reverse { 2 } else { 1 }).saturating_mul(iterations)
}

/// Start times (ms after the click) that the flat effect list plays at, effect after effect.
fn flat_starts(anims: &[&Animation]) -> Vec<u32> {
    let (mut begin, mut end) = (0u32, 0u32);
    anims
        .iter()
        .map(|a| {
            if a.start == AnimStart::AfterPrevious {
                begin = end;
            }
            let start = begin.saturating_add(a.delay_ms);
            end = end.max(start.saturating_add(span_ms(a)));
            start
        })
        .collect()
}

/// PowerPoint places each effect at the delays of all its enclosing time nodes, so a file may list
/// effects out of time order (a countdown written first, then effects at 5 s placed only by their
/// parent's delay). The flat list only knows "after/with previous" plus the effect's own delay, so
/// a click group listed out of time order, whose flat reading disagrees with the file, is sorted by
/// start time and its starts and delays rewritten to land every effect where PowerPoint plays it.
/// Every other group is left untouched.
fn place_by_parent_delays(out: &mut [(Animation, u32, String, bool)], at: &[(Option<u32>, usize, u32)]) {
    let mut groups: Vec<Vec<usize>> = vec![];
    let mut slot: std::collections::HashMap<(Option<u32>, usize), usize> = std::collections::HashMap::new();
    for (i, &(t, g, _)) in at.iter().enumerate() {
        let n = *slot.entry((t, g)).or_insert_with(|| {
            groups.push(vec![]);
            groups.len() - 1
        });
        groups[n].push(i);
    }
    for idx in groups {
        // More than one click in a group means the tree isn't one click per group: leave it.
        if idx.iter().skip(1).any(|&i| out[i].0.start == AnimStart::OnClick) {
            continue;
        }
        let abs: Vec<u32> = idx.iter().map(|&i| at[i].2.saturating_add(out[i].0.delay_ms)).collect();
        // Only a file that lists effects out of time order needs this: files PowerPoint or DeckCraft
        // save are in order, and their reading stays exactly as before.
        if abs.is_sorted() {
            continue;
        }
        let flat = flat_starts(&idx.iter().map(|&i| &out[i].0).collect::<Vec<_>>());
        if flat == abs {
            continue;
        }
        // The group's click stays on whichever effect now plays first.
        let had_click = out[idx[0]].0.start == AnimStart::OnClick;
        let mut order: Vec<usize> = (0..idx.len()).collect();
        order.sort_by_key(|&k| abs[k]);
        let mut sorted: Vec<(Animation, u32, String, bool)> = order.iter().map(|&k| out[idx[k]].clone()).collect();
        let (mut begin, mut end) = (0u32, 0u32);
        for (n, (&k, item)) in order.iter().zip(sorted.iter_mut()).enumerate() {
            let a = &mut item.0;
            let t = abs[k];
            if n == 0 && had_click {
                a.start = AnimStart::OnClick;
                a.delay_ms = t;
            } else if a.start == AnimStart::AfterPrevious && t >= end {
                begin = end;
                a.delay_ms = t - end;
            } else {
                a.start = AnimStart::WithPrevious;
                a.delay_ms = t.saturating_sub(begin);
            }
            end = end.max(t.saturating_add(span_ms(a)));
        }
        for (&i, item) in idx.iter().zip(sorted) {
            out[i] = item;
        }
    }
}

fn max_dur(e: &El, depth: usize) -> Option<u32> {
    if depth > 64 {
        return None;
    }
    let mut best: Option<u32> = None;
    for c in e.elements() {
        if c.is(Local("cTn"))
            && let Some(d) = ms_attr(c, "dur")
            && d > 1
        {
            best = Some(best.map_or(d, |b: u32| b.max(d)));
        }
        if let Some(d) = max_dur(c, depth + 1) {
            best = Some(best.map_or(d, |b| b.max(d)));
        }
    }
    best
}

/// Does every behaviour time node (`p:cBhvr/p:cTn`) under the effect node `c` carry `autoRev`?
fn behaviour_auto_reverses(c: &El) -> bool {
    let behaviours: Vec<&El> = c.find_all(Local("cBhvr")).collect();
    !behaviours.is_empty()
        && behaviours.iter().all(|b| b.child(Local("cTn")).and_then(|t| t.attr_local("autoRev").and_then(value::to_bool)).unwrap_or(false))
}

/// Volume, mute, Loop until Stopped, Hide While Not Playing and Play Full Screen live in the timing tree
/// (`p:video`/`p:audio` > `p:cMediaNode`), not on the picture: copy them onto the target's `MediaClip`.
pub fn media_settings(timing: &El, ctx: &IdCtx, shapes: &mut [Shape]) {
    let nodes: Vec<&El> = ["video", "audio"].into_iter().flat_map(|tag| timing.find_all(Local(tag))).collect();
    for node in nodes.into_iter().take(10_000) {
        let Some(cm) = node.child(Local("cMediaNode")) else { continue };
        let Some(id) =
            cm.path(&[Local("tgtEl"), Local("spTgt")]).and_then(|t| t.attr_local("spid").and_then(value::to_u32_lossy)).and_then(|f| ctx.lookup(f))
        else {
            continue;
        };
        let Some(ShapeKind::Media(clip)) = find_shape_mut(shapes, id).map(|s| &mut s.kind) else { continue };
        if let Some(v) = cm.attr_local("vol").and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| v.is_finite()) {
            clip.volume = (v / 100_000.0).clamp(0.0, 1.0);
        }
        if cm.attr_local("mute").and_then(value::to_bool) == Some(true) {
            clip.volume = 0.0;
        }
        if cm.attr_local("showWhenStopped").and_then(value::to_bool) == Some(false) {
            clip.hide_while_not_playing = true;
        }
        if cm.child(Local("cTn")).and_then(|c| c.attr_local("repeatCount")) == Some("indefinite") {
            clip.loop_play = true;
        }
        if node.attr_local("fullScrn").and_then(value::to_bool) == Some(true) {
            clip.full_screen = true;
        }
    }
}

/// Flatten the timing tree into the Animation Pane list.
pub fn animations(imp: &mut Imp, part: &Part, ctx: &IdCtx, timing: &El, shapes: &[Shape]) -> Vec<Animation> {
    let _ = (imp, part);
    let Some(tn) = timing.child(Local("tnLst")) else { return vec![] };
    let mut found = vec![];
    let kept = kept_candidates(timing).into_iter().map(std::ptr::from_ref).collect();
    collect(tn, At { trigger: None, group: 0, offset: 0 }, &kept, &mut 0, &mut found, 0);
    // Paragraph builds (`bldP build="p"`) by (spid, grpId).
    let by_para: Vec<(u32, String)> = timing
        .child(Local("bldLst"))
        .map(|b| {
            b.children(Local("bldP"))
                .filter(|p| p.attr_local("build") == Some("p"))
                .filter_map(|p| Some((p.attr_local("spid").and_then(value::to_u32_lossy)?, p.attr_local("grpId").unwrap_or("0").to_string())))
                .collect()
        })
        .unwrap_or_default();
    let mut out: Vec<(Animation, u32, String, bool)> = vec![];
    let mut at: Vec<(Option<u32>, usize, u32)> = vec![];
    for f in found {
        let c = f.ctn;
        let class = AnimClass::from_xml(c.attr_local("presetClass").unwrap_or("entr"));
        let preset = c.attr_local("presetID").and_then(value::to_u32_lossy).unwrap_or(0);
        let sub = c.attr_local("presetSubtype").and_then(value::to_u32_lossy).unwrap_or(0);
        let Some(tgt) = c.find(Local("spTgt")) else { continue };
        let Some(file_id) = tgt.attr_local("spid").and_then(value::to_u32_lossy) else { continue };
        let Some(shape) = ctx.lookup(file_id) else { continue };
        let paragraph = tgt.path(&[Local("txEl"), Local("pRg")]).and_then(|p| p.attr_local("st").and_then(value::to_u32_lossy));
        let effect = maps::effect_for_preset(class, preset).unwrap_or_else(|| maps::fallback_effect(class));
        // PowerPoint writes Float Down as its own preset (47), not as Float with a direction.
        let (effect, option) = match (class, preset) {
            (AnimClass::Entrance, 47) => ("float", "d".to_string()),
            (AnimClass::Exit, 47) => ("floatOut", "d".to_string()),
            _ => (effect, maps::option_from_subtype(effect, sub)),
        };
        let start = match c.attr_local("nodeType") {
            Some("clickEffect") => AnimStart::OnClick,
            Some("afterEffect") => AnimStart::AfterPrevious,
            _ => AnimStart::WithPrevious,
        };
        let mut a = Animation {
            shape,
            class,
            effect: effect.to_string(),
            option,
            start,
            duration_ms: max_dur(c, 0).unwrap_or(0),
            delay_ms: c.path(&[Local("stCondLst"), Local("cond")]).and_then(|d| ms_attr(d, "delay")).unwrap_or(0),
            paragraph,
            trigger: f.trigger.and_then(|t| ctx.lookup(t)),
            preset_id: Some(preset),
            preset_subtype: Some(sub),
            // PowerPoint's "Auto-reverse" is `autoRev` on the behaviour nodes (`p:cBhvr/p:cTn`); Color Pulse
            // always writes it there and plays back and forth on its own, so it isn't read as the option.
            auto_reverse: c.attr_local("autoRev").and_then(value::to_bool).unwrap_or(false) || (effect != "colorPulse" && behaviour_auto_reverses(c)),
            // PowerPoint's "Rewind when done playing" is `fill="remove"` on the effect node.
            rewind: c.attr_local("fill") == Some("remove"),
            smooth_start: c.attr_local("accel").and_then(value::to_f64).map(|v| v / 100_000.0).unwrap_or(0.0),
            smooth_end: c.attr_local("decel").and_then(value::to_f64).map(|v| v / 100_000.0).unwrap_or(0.0),
            bounce_end: c.attr_local("bounceEnd").and_then(value::to_f64).map(|v| (v / 100_000.0).clamp(0.0, 1.0)).unwrap_or(0.0),
            ..Default::default()
        };
        a.repeat = match c.attr_local("repeatCount") {
            Some("indefinite") => u32::MAX,
            Some(v) => v.parse::<f64>().ok().filter(|v| v.is_finite()).map(|v| (v / 1000.0).round().clamp(1.0, 10_000.0) as u32).unwrap_or(1),
            None => 1,
        };
        if let Some(m) = c.find(Local("animMotion")) {
            a.path = m.attr_local("path").map(String::from);
        }
        if let Some(r) = c.find(Local("animRot")) {
            a.amount = r.attr_local("by").and_then(value::to_f64).map(|v| v / 60_000.0);
            if a.effect == "spin" && a.amount.is_some_and(|v| v < 0.0) {
                a.option = "counterClockwise".into();
            }
        } else if let Some(s) = c.find(Local("animScale")).and_then(|s| s.child(Local("by"))) {
            a.amount = s.attr_local("x").and_then(value::to_f64).map(|v| v / 100_000.0);
        }
        if let Some(clr) = c.find(Local("animClr")).and_then(|x| x.child(Local("to"))) {
            a.color = dml::color(clr);
        }
        let grp = c.attr_local("grpId").unwrap_or("0").to_string();
        let build = paragraph.is_some() && by_para.iter().any(|(s, g)| *s == file_id && *g == grp);
        out.push((a, file_id, grp, build));
        at.push((f.trigger, f.group, f.offset));
    }
    place_by_parent_delays(&mut out, &at);
    // A paragraph build's effects, one per paragraph, become one by-paragraph animation only when
    // the timeline plays that back exactly: PowerPoint lets each paragraph keep its own start and
    // effect, and other shapes' effects can sit between them.
    let same_build =
        |x: &(Animation, u32, String, bool), y: &(Animation, u32, String, bool)| x.3 && y.3 && x.1 == y.1 && x.2 == y.2 && x.0.trigger == y.0.trigger;
    let mut anims = Vec::with_capacity(out.len());
    for run in out.chunk_by(same_build) {
        let effects: Vec<&Animation> = run.iter().map(|(a, ..)| a).collect();
        let build = run.first().is_some_and(|r| r.3);
        let text = effects.first().and_then(|a| find_shape(shapes, a.shape)).and_then(|s| s.text.as_ref());
        match (effects.first(), text) {
            (Some(first), Some(text)) if build && plays_as_build(&effects, text) => {
                anims.push(Animation { text_build: TextBuild::ByParagraph, paragraph: None, ..(*first).clone() });
            }
            _ => anims.extend(effects.into_iter().cloned()),
        }
    }
    anims
}

/// Are `effects` (paragraph effects of one shape, in file order) what a by-paragraph build of the
/// first one plays: one effect per paragraph the build animates, in paragraph order, later top
/// paragraphs on click (after previous when the build doesn't start on click), deeper ones with
/// their parent, all with the same settings?
fn plays_as_build(effects: &[&Animation], text: &TextBody) -> bool {
    let roles = paragraph_build_roles(text);
    let expected = roles.iter().enumerate().filter(|(i, r)| match r {
        BuildRole::Top => true,
        BuildRole::Member(_) => text.paragraphs.get(*i).is_some_and(build_filled),
        BuildRole::Unowned => false,
    });
    let Some(first) = effects.first() else { return false };
    let settings = |a: &Animation| Animation { start: AnimStart::OnClick, paragraph: None, ..a.clone() };
    let base = settings(first);
    let mut matched = 0;
    for (k, (i, role)) in expected.enumerate() {
        let Some(a) = effects.get(k) else { return false };
        let start_ok = match role {
            BuildRole::Top if k == 0 => true,
            BuildRole::Top if first.start == AnimStart::OnClick => a.start == AnimStart::OnClick,
            BuildRole::Top => a.start == AnimStart::AfterPrevious,
            _ => a.start == AnimStart::WithPrevious,
        };
        if a.paragraph != u32::try_from(i).ok() || !start_ok || settings(a) != base {
            return false;
        }
        matched = k + 1;
    }
    matched == effects.len()
}
