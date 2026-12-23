//! Which of the app's transitions a stored one is.

use craft_timeline::build::transition_effect;
use craft_timeline::interchange::{Catalog, EffectInstance};
use craft_timeline::report::Report;

use crate::read::SourceTransition;

/// The app's effect for `t`: by the name shown when it is one the app knows, else by its match name,
/// which is the same in every language. Otherwise it is reported and becomes a dissolve.
pub(super) fn effect_of(catalog: &dyn Catalog, t: &SourceTransition, audio: bool, report: &mut Report) -> EffectInstance {
    let english = t.match_name.as_deref().map(english_names).unwrap_or_default();
    let mut names = std::iter::once(&t.name).chain(&english);
    names.find_map(|name| known_effect(catalog, name, audio)).unwrap_or_else(|| transition_effect(catalog, &t.name, audio, report))
}

/// The effect for `name`, if the app has it.
fn known_effect(catalog: &dyn Catalog, name: &str, audio: bool) -> Option<EffectInstance> {
    let mut report = Report::default();
    let effect = transition_effect(catalog, name, audio, &mut report);
    report.is_empty().then_some(effect)
}

/// The English names of a match name such as `AE.ADBE Dip To Black` or `AE.AE_Impact_Dip_To_Black`.
/// The `ADBE` transitions are shown as "(Legacy)" since the others came, so that name goes first.
fn english_names(match_name: &str) -> Vec<String> {
    let id = match_name.strip_prefix("AE.").unwrap_or(match_name);
    if let Some(name) = id.strip_prefix("ADBE ") {
        let name = name.strip_suffix(" New").unwrap_or(name);
        return vec![format!("{name} (Legacy)"), respelled(name)];
    }
    let impact = id.strip_prefix("AE_").unwrap_or(id).strip_prefix("Impact_");
    impact.map(|name| respelled(&name.replace('_', " "))).into_iter().collect()
}

/// The name shown for the match names that spell theirs differently.
fn respelled(name: &str) -> String {
    match name {
        "MorphCut" => "Morph Cut",
        "Blur To Color" => "Dip to Color",
        _ => name,
    }
    .to_string()
}
