//! `TypingRun<C>`: the draft, rejected text, commit, cancel, escape rule and limits of a text part (18.2).

use crate::codec::{Codec, NotAValue, ParseNote};
use crate::value::GestureId;

/// The state a [`TypingRun`] keeps per text part.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct EditRun<V> {
    /// The value when the run began; relative input and a cancel use it.
    pub start: V,
    /// The text being typed; `None` while no run is open.
    pub draft: Option<String>,
    /// The draft is not a value of the codec.
    pub error: Option<NotAValue>,
    /// The last text a commit refused and the value it left in place.
    pub rejected: Option<(String, V)>,
    /// An IME composition is under way in the part.
    pub composing: bool,
    /// The gesture the run is, for the undo step it names.
    pub gesture: GestureId,
    /// The number [`TypingRun::rewrite`] read from the draft before the codec held it to its range
    /// ([`ParseNote::held`]). The rewrite replaced the draft with the held value's text, so a commit of that text reports
    /// what the typed entry would have, until an edit changes the draft.
    pub rewrote_held: Option<f64>,
}

impl<V: Clone> EditRun<V> {
    /// No run is open; `start` is the value shown.
    pub fn new(start: V) -> Self {
        EditRun { start, draft: None, error: None, rejected: None, composing: false, gesture: GestureId::default(), rewrote_held: None }
    }

    /// A run is open.
    pub fn is_open(&self) -> bool {
        self.draft.is_some()
    }
}

/// What Escape does to a draft.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum EscapeRule {
    /// Drop the draft and show the value from before the run.
    #[default]
    Restore,
    /// Escape clears the text and commits the empty text; it never restores. A host passes Escape on only while
    /// the text is already empty (a search field).
    Clear,
}

/// What typing did to the run.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Typed<V> {
    /// The draft changed; no value follows from it yet.
    Draft,
    /// The draft parsed and applies as typed.
    Apply(V),
}

/// How a commit ended.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Ended<V> {
    /// The draft parsed to this value and the run closed.
    Commit(V),
    /// The draft is not a value; the run stays open.
    Rejected,
    /// No run was open.
    Idle,
}

/// What Escape did.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Escaped<V> {
    /// The draft was cleared and the run closed on the empty text's value.
    Cleared(V),
    /// The run closed; the value from before it comes back.
    Restore(V),
    /// No run was open.
    Idle,
}

/// The behaviour of a text part over a codec.
#[derive(Clone, Debug)]
pub struct TypingRun<C: Codec> {
    codec: C,
    live: bool,
    limit: Option<usize>,
    escape: EscapeRule,
}

impl<C: Codec> TypingRun<C> {
    /// A run that applies a draft as typed when the codec says so, with no length limit.
    pub fn new(codec: C) -> Self {
        TypingRun { codec, live: false, limit: None, escape: EscapeRule::Restore }
    }

    /// Whether every parsable draft applies as typed, whatever the codec says.
    #[must_use]
    pub fn live(mut self, live: bool) -> Self {
        self.live = live;
        self
    }

    /// The most characters a draft holds.
    #[must_use]
    pub fn limit(mut self, limit: usize) -> Self {
        self.limit = Some(limit);
        self
    }

    /// What Escape does.
    #[must_use]
    pub fn escape_rule(mut self, rule: EscapeRule) -> Self {
        self.escape = rule;
        self
    }

    /// The codec.
    pub fn codec(&self) -> &C {
        &self.codec
    }

    /// The text to show: the draft, else the value's text.
    pub fn shown(&self, run: &EditRun<C::Value>, value: &C::Value) -> String {
        run.draft.clone().unwrap_or_else(|| self.codec.format(value))
    }

    /// Opens the run on `start` when none is open.
    pub fn open(&self, run: &mut EditRun<C::Value>, start: &C::Value) {
        if !run.is_open() {
            run.start = start.clone();
            run.draft = Some(self.codec.format(start));
            run.error = None;
            run.rejected = None;
        }
    }

    /// The draft is now `text`: characters the codec refuses and characters past the limit drop out. The `bool`
    /// is whether the codec's `filter` dropped a character of this edit; characters past the limit do not set it.
    pub fn edit(&self, run: &mut EditRun<C::Value>, start: &C::Value, text: &str) -> (Typed<C::Value>, bool) {
        if !run.is_open() {
            run.start = start.clone();
        }
        let mut draft: String = text.chars().filter(|c| self.codec.filter(*c)).collect();
        let dropped = draft.chars().count() != text.chars().count();
        if let Some(limit) = self.limit
            && let Some((at, _)) = draft.char_indices().nth(limit)
        {
            draft.truncate(at);
        }
        run.rejected = None;
        if run.draft.as_deref() != Some(draft.as_str()) {
            run.rewrote_held = None;
        }
        let parsed = self.codec.parse(&draft, &run.start);
        run.error = parsed.as_ref().err().copied();
        let applies = C::DRAFTS_ARE_VALUES || self.live || self.codec.applies_as_typed(&draft);
        let typed = match parsed {
            Ok(value) if applies => Typed::Apply(value),
            _ => Typed::Draft,
        };
        run.draft = Some(draft);
        (typed, dropped)
    }

    /// Replaces the draft with the codec's normal form of the value it reads (`Codec::normalise`, as a commit
    /// shows it); whether it read one. The run stays open, so nothing applies. An entry the codec held to its range
    /// keeps the number it typed in [`EditRun::rewrote_held`], so the commit that follows still reports it.
    pub fn rewrite(&self, run: &mut EditRun<C::Value>) -> bool {
        let Some(draft) = run.draft.as_deref() else { return false };
        let Ok((value, note)) = self.codec.parse_tagged(draft, &run.start) else { return false };
        let normal = self.codec.normalise(draft, &value);
        // A second rewrite of the rewritten text reads no held number, so it keeps the first one's.
        run.rewrote_held = note.held.or(run.rewrote_held);
        run.draft = Some(normal);
        run.error = None;
        run.rejected = None;
        true
    }

    /// Commits the draft: a value closes the run, a draft that is no value keeps it open.
    pub fn commit(&self, run: &mut EditRun<C::Value>) -> Ended<C::Value> {
        self.commit_tagged(run).0
    }

    /// [`commit`](Self::commit), with the note of the committed text (`Codec::parse_tagged`); the default note for a
    /// rejected or idle run.
    pub fn commit_tagged(&self, run: &mut EditRun<C::Value>) -> (Ended<C::Value>, ParseNote) {
        let Some(draft) = run.draft.as_deref() else { return (Ended::Idle, ParseNote::default()) };
        match self.codec.parse_tagged(draft, &run.start) {
            Ok((value, mut note)) => {
                run.draft = None;
                run.error = None;
                note.held = note.held.or(run.rewrote_held.take());
                (Ended::Commit(value), note)
            }
            Err(error) => {
                run.error = Some(error);
                run.rejected = Some((draft.to_owned(), run.start.clone()));
                (Ended::Rejected, ParseNote::default())
            }
        }
    }

    /// Closes the run without a commit and returns the value from before it; `None` when no run was open.
    pub fn cancel(&self, run: &mut EditRun<C::Value>) -> Option<C::Value> {
        run.draft.take()?;
        run.error = None;
        Some(run.start.clone())
    }

    /// Applies the escape rule. A codec that refuses the empty text keeps the cleared draft open under
    /// [`EscapeRule::Clear`].
    pub fn escape(&self, run: &mut EditRun<C::Value>) -> Escaped<C::Value> {
        match (&run.draft, self.escape) {
            (None, _) => Escaped::Idle,
            (Some(_), EscapeRule::Clear) => {
                run.draft = Some(String::new());
                match self.commit(run) {
                    Ended::Commit(value) => Escaped::Cleared(value),
                    _ => Escaped::Idle,
                }
            }
            _ => self.cancel(run).map_or(Escaped::Idle, Escaped::Restore),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::NumberCodec;

    #[test]
    fn a_number_run_applies_on_commit_rejects_bad_text_and_restores_on_escape() {
        let typing = TypingRun::new(NumberCodec::default());
        let mut run = EditRun::new(Some(1.0));
        assert_eq!(typing.edit(&mut run, &Some(1.0), "2+x").0, Typed::Draft);
        assert_eq!(run.error, Some(NotAValue));
        assert_eq!(typing.commit(&mut run), Ended::Rejected, "the run stays open on a refused commit");
        assert!(run.is_open() && run.rejected.is_some());
        assert_eq!(typing.edit(&mut run, &Some(1.0), "2+3").0, Typed::Draft, "a number applies on commit");
        assert_eq!(typing.commit(&mut run), Ended::Commit(Some(5.0)));
        assert_eq!(typing.commit(&mut run), Ended::Idle);
        typing.edit(&mut run, &Some(5.0), "9");
        assert_eq!(typing.escape(&mut run), Escaped::Restore(Some(5.0)));
    }

    /// A number that stays within `0..=10`: a larger entry applies the top and notes what was typed.
    #[derive(Clone)]
    struct Held;

    impl Codec for Held {
        type Value = f64;

        fn format(&self, v: &f64) -> String {
            v.to_string()
        }

        fn parse(&self, text: &str, start: &f64) -> Result<f64, NotAValue> {
            self.parse_tagged(text, start).map(|(value, _)| value)
        }

        fn parse_tagged(&self, text: &str, _start: &f64) -> Result<(f64, ParseNote), NotAValue> {
            let typed: f64 = text.parse().map_err(|_| NotAValue)?;
            let mut note = ParseNote::default();
            if typed > 10.0 {
                note.held = Some(typed);
            }
            Ok((typed.min(10.0), note))
        }
    }

    /// A rewrite shows the held value's text, and the commit of that text still reports the number that was typed, until the
    /// draft is edited again (storytold/photocraft#21736).
    #[test]
    fn a_commit_after_a_rewrite_reports_the_number_the_codec_held() {
        let typing = TypingRun::new(Held);
        let mut straight = EditRun::new(1.0);
        typing.edit(&mut straight, &1.0, "50");
        let direct = typing.commit_tagged(&mut straight).1;
        assert!(direct.held.is_some(), "the codec held the entry");

        let mut run = EditRun::new(1.0);
        typing.edit(&mut run, &1.0, "50");
        assert!(typing.rewrite(&mut run));
        assert_ne!(run.draft.as_deref(), Some("50"), "the draft shows the held value");
        let (ended, note) = typing.commit_tagged(&mut run);
        assert_eq!(ended, Ended::Commit(10.0));
        assert_eq!(note.held, direct.held, "the same number is reported as when committed straight");

        typing.edit(&mut run, &1.0, "50");
        typing.rewrite(&mut run);
        typing.edit(&mut run, &1.0, "5");
        assert_eq!(typing.commit_tagged(&mut run).1.held, None, "an edit after the rewrite drops it");

        typing.edit(&mut run, &1.0, "5");
        typing.rewrite(&mut run);
        assert_eq!(typing.commit_tagged(&mut run).1.held, None, "an entry inside the range reports nothing");
    }

    /// A field's value can change under a half-typed draft (a panel's selection changes): the draft and the value the
    /// run began from must stay, so the commit and Escape work from what the user started typing over.
    #[test]
    fn a_draft_survives_an_outside_value_change_until_commit() {
        let typing = TypingRun::new(NumberCodec::default());
        let (began, outside) = (Some(12.0), Some(24.0));
        let mut run = EditRun::new(began);
        typing.edit(&mut run, &began, "+");
        typing.edit(&mut run, &outside, "+6");
        assert_eq!(typing.shown(&run, &outside), "+6", "the open draft is shown, not the value that changed under it");
        assert_eq!(run.start, began, "the run keeps the value it began from");
        assert_eq!(typing.commit(&mut run), Ended::Commit(Some(18.0)), "relative input applies to the value the run began from");

        typing.edit(&mut run, &began, "9");
        typing.edit(&mut run, &outside, "90");
        assert_eq!(typing.escape(&mut run), Escaped::Restore(began), "Escape restores the value from before the run");
    }
}
