//! `StateSet`: what a style resolves against.

use craft_theme::{Flags, Mix, Resolve, State, StateMix, Stateful};

/// The state of a component or one of its parts at step 12: the interaction state, the value flags and the
/// animated blend. `StateSet.flags` is the only source of AccessKit states.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct StateSet {
    /// Disabled, pressed, hover or rest; `Flags::OPEN` counts as pressed.
    pub state: State,
    /// The merged value flags.
    pub flags: Flags,
    /// The animated hover, press and on values.
    pub t: StateMix,
    // Only paint blends the focus flag. Accessibility and keyboard navigation read the real flag.
    focus_mix: Option<f32>,
    focus_visible: bool,
    ring: f32,
    pub(crate) fading_part: Option<craft_behavior::PartRef>,
}

impl StateSet {
    /// A state set.
    pub const fn new(state: State, flags: Flags, t: StateMix) -> Self {
        StateSet {
            state,
            flags,
            t,
            focus_mix: None,
            ring: if flags.contains(Flags::FOCUSED) && flags.contains(Flags::FOCUS_VISIBLE) { 1.0 } else { 0.0 },
            focus_visible: flags.contains(Flags::FOCUS_VISIBLE),
            fading_part: None,
        }
    }

    pub(crate) fn with_focus_mix(mut self, mix: f32) -> Self {
        if mix != f32::from(u8::from(self.flags.contains(Flags::FOCUSED))) {
            self.focus_mix = Some(mix);
        }
        self
    }

    pub(crate) fn focus_paint(mut self, mix: f32, ring: f32, (visible, part): (bool, Option<craft_behavior::PartRef>)) -> Self {
        self = self.with_focus_mix(mix);
        self.ring = ring;
        if self.focus_mix.is_some() {
            self.focus_visible = visible;
        }
        if ring > 0.0 {
            self.fading_part = part;
        }
        self
    }

    pub(crate) fn ring_opacity(&self) -> f32 {
        self.ring
    }

    /// The component is disabled.
    pub fn is_disabled(&self) -> bool {
        self.state == State::Disabled
    }

    /// The value of `look` in this state.
    pub fn resolve<T: Mix>(&self, look: &Stateful<T>) -> T {
        if let Some(t) = self.focus_mix {
            let rest_flags = self.flags - (Flags::FOCUSED | Flags::FOCUS_VISIBLE);
            let rest = look.resolve(self.state, rest_flags, self.t);
            let mut focused_flags = rest_flags | Flags::FOCUSED;
            focused_flags.set(Flags::FOCUS_VISIBLE, self.focus_visible);
            let focused = look.resolve(self.state, focused_flags, self.t);
            rest.mix(focused, t)
        } else {
            look.resolve(self.state, self.flags, self.t)
        }
    }
}

impl Default for StateSet {
    fn default() -> Self {
        StateSet::new(State::Rest, Flags::empty(), StateMix::REST)
    }
}
