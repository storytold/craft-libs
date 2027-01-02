//! Per-face bounded shaping plan reuse.

use std::sync::{Arc, Mutex};

use harfrust::{Direction, Feature, Font, Language, Script, ShapePlan, ShapePlanKey};

/// A cache for one font face at one variation setting. Do not share it across faces or settings.
/// Plans are created outside the lock, then checked again to avoid retaining duplicates.
#[derive(Default)]
pub(crate) struct ShapePlanCache {
    plans: Mutex<Vec<Arc<ShapePlan>>>,
}

impl ShapePlanCache {
    /// Maximum number of plans retained; the oldest is evicted when this is reached.
    pub(crate) const CAPACITY: usize = 32;

    /// Returns a matching plan or builds and retains one for this face.
    pub(crate) fn get_or_create(
        &self,
        font: &Font,
        direction: Direction,
        script: Option<Script>,
        language: Option<&Language>,
        features: &[Feature],
    ) -> Arc<ShapePlan> {
        let key = ShapePlanKey::new(font, script, direction).language(language).features(features);
        let kept = |plans: &[Arc<ShapePlan>]| plans.iter().rev().find(|p| key.matches(p)).cloned();
        if let Some(plan) = kept(&self.plans.lock().unwrap_or_else(|e| e.into_inner())) {
            return plan;
        }
        let plan = Arc::new(ShapePlan::new(font, direction, script, language, features));
        let mut plans = self.plans.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(made) = kept(&plans) {
            return made;
        }
        if plans.len() >= Self::CAPACITY {
            plans.remove(0);
        }
        plans.push(plan.clone());
        plan
    }

    /// Number of retained plans.
    pub(crate) fn len(&self) -> usize {
        self.plans.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
}
