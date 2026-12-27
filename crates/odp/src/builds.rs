//! Per-paragraph effects that together play as one "by paragraph" build, folded into that build.

use craft_pptx::anim::{AnimStart, Animation, BuildRole, TextBuild, build_filled, paragraph_build_roles};
use craft_pptx::text::TextBody;
use craft_pptx::{Slide, find_shape};

/// Folds the runs of `slide`'s effects that play as one build.
pub fn fold(slide: &mut Slide) {
    let same = |x: &Animation, y: &Animation| {
        let own = |a: &Animation| a.paragraph.is_some() && a.text_build == TextBuild::AsOne;
        own(x) && own(y) && x.shape == y.shape && x.trigger == y.trigger
    };
    let mut folded = Vec::with_capacity(slide.animations.len());
    for run in slide.animations.chunk_by(same) {
        let effects: Vec<&Animation> = run.iter().collect();
        let text = effects.first().and_then(|a| find_shape(&slide.shapes, a.shape)).and_then(|s| s.text.as_ref());
        if let (Some(first), Some(text)) = (effects.first(), text)
            && run.len() > 1
            && plays_as_build(&effects, text)
        {
            folded.push(Animation { text_build: TextBuild::ByParagraph, paragraph: None, ..(*first).clone() });
        } else {
            folded.extend(run.iter().cloned());
        }
    }
    slide.animations = folded;
}

fn span_ms(a: &Animation) -> u32 {
    let iterations = if a.repeat == u32::MAX || a.repeat <= 1 { 1 } else { a.repeat.min(1_000) };
    a.duration_ms.saturating_mul(if a.auto_reverse { 2 } else { 1 }).saturating_mul(iterations)
}
fn plays_as_build(effects: &[&Animation], text: &TextBody) -> bool {
    let Some(first) = effects.first() else { return false };
    if first.start != AnimStart::OnClick && (span_ms(first) != 500 || first.delay_ms != 0) {
        return false;
    }
    let roles = paragraph_build_roles(text);
    let expected = roles.iter().enumerate().filter(|(i, r)| match r {
        BuildRole::Top => true,
        BuildRole::Member(_) => text.paragraphs.get(*i).is_some_and(build_filled),
        BuildRole::Unowned => false,
    });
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
