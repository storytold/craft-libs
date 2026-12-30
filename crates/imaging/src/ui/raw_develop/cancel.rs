//! The question Cancel asks before it drops changes to the photos (photocraft#27671).

use std::sync::Arc;

use craft_behavior::{EditEvent, Mixed};
use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, Props as _, Show as _};
use craft_ui::dialog::{DialogResult, Prompt};
use craft_ui::runtime::words::CommonWords;
use craft_ui::sections::{DialogRole, FooterButton};
use egui::{Context, Ui};

use super::words::RawDevelopWords;
use super::{Demosaic, RawDevelopEvent, RawDevelopResult, RawDevelopWorkspace, RawFilmItem, RawLabel, merge_changes};
use crate::raw::RawDevelopSettings;

/// What a photo opened with: what Cancel goes back to.
struct Opened {
    settings: RawDevelopSettings,
    demosaic: Option<Demosaic>,
    marks: Marks,
}

/// A photo's stars, label, reject and delete marks.
type Marks = (u8, Option<RawLabel>, bool, bool);

fn marks(item: &RawFilmItem) -> Marks {
    (item.rating, item.label, item.rejected, item.delete)
}

/// `loaded`, but with the `opened` value of each field that is no longer at it `now`. `None` when that is no settings.
fn loaded_but_for_edits(opened: &RawDevelopSettings, now: &RawDevelopSettings, loaded: &RawDevelopSettings) -> Option<RawDevelopSettings> {
    if opened == now {
        return Some(loaded.clone());
    }
    let [now, opened, mut merged] = [now, opened, loaded].map(|settings| serde_json::to_value(settings).ok());
    merge_changes(now.as_ref()?, opened.as_ref()?, merged.as_mut()?);
    serde_json::from_value(merged?).ok()
}

/// The answer given to the question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    Yes,
    No,
}

/// Whether Cancel asks, and the open question.
pub(super) struct CancelGuard {
    asks: bool,
    opened: Vec<Opened>,
    demosaic: Option<Demosaic>,
    /// The question shows.
    asking: bool,
    /// The question's "Don't show again" box.
    skip: bool,
    answer: Option<Answer>,
    /// The next pass closes the window: this one reports that the app is to stop asking, and the events of the pass that
    /// closes a workspace are dropped with it.
    closing: bool,
    /// The window closed, for a caller whose open binding keeps no value.
    shut: bool,
}

impl CancelGuard {
    /// A guard that asks when `asks`, over the photos as they open.
    pub(super) fn new(asks: bool, photos: &[RawFilmItem], demosaic: Option<Demosaic>) -> Self {
        let opened = photos
            .iter()
            .map(|item| Opened { settings: item.settings.clone().unwrap_or_default(), demosaic: item.demosaic, marks: marks(item) })
            .collect();
        CancelGuard { asks, opened, demosaic, asking: false, skip: false, answer: None, closing: false, shut: false }
    }

    /// The app loads photo `index`, which is at `now`, with `loaded`. Each value nobody changed since the window opened is
    /// only known now, so it is what the photo opened with; a value changed before keeps the one it opened with.
    pub(super) fn loads(&mut self, index: usize, now: (&RawDevelopSettings, Option<Demosaic>), loaded: (&RawDevelopSettings, Option<Demosaic>)) {
        let Some(opened) = self.opened.get_mut(index) else { return };
        if let Some(settings) = loaded_but_for_edits(&opened.settings, now.0, loaded.0) {
            opened.settings = settings;
        }
        if opened.demosaic == now.1 {
            opened.demosaic = loaded.1;
        }
    }

    /// Whether the window closes in this pass or the next one, whatever the app answers to an OK it still holds.
    pub(super) fn closing(&self) -> bool {
        self.closing
    }

    /// Whether the window shows, for the caller's binding `open`.
    pub(super) fn is_open(&self, open: &Bind<'_, bool>) -> bool {
        open.value().copied().unwrap_or(!self.shut)
    }

    /// The window closed: tells the caller's binding `open`.
    pub(super) fn shut(&mut self, open: &mut Bind<'_, bool>) {
        self.shut = true;
        let _ = open.reborrow().apply(&EditEvent::set(Mixed::Same(true), false, Arc::from(""), None));
    }

    /// Shows the question while it is open and keeps its answer for `settle_cancel`.
    pub(super) fn show(&mut self, ui: &mut Ui, words: &RawDevelopWords, common: &CommonWords) {
        if !self.asking {
            return;
        }
        let skip = &mut self.skip;
        let mut open = true;
        let shown = Prompt::new(words.cancel_title.clone(), words.cancel_question.clone())
            .answers([
                FooterButton::new(words.cancel_yes.clone(), DialogRole::Destructive),
                FooterButton::new(words.cancel_no.clone(), DialogRole::Cancel),
            ])
            .extras(|ui| {
                Checkbox::new(Bind::bound(&mut *skip)).label(common.dont_show_again.clone()).show(ui);
            })
            .opened(Bind::bound(&mut open))
            .show(ui);
        self.answer = match shown.picked {
            Some(0) => Some(Answer::Yes),
            Some(_) => Some(Answer::No),
            None if !open => Some(Answer::No),
            None => None,
        };
    }
}

impl RawDevelopWorkspace {
    /// Whether a photo has other settings, marks or another demosaic than it opened with. An edit that was undone is no
    /// change.
    fn changed(&self) -> bool {
        if self.filmstrip.is_empty() {
            return self.settings != self.opened || self.demosaic != self.cancel.demosaic;
        }
        self.filmstrip.iter().zip(&self.cancel.opened).enumerate().any(|(index, (item, opened))| {
            self.settings_of(index) != opened.settings || item.demosaic != opened.demosaic || marks(item) != opened.marks
        })
    }

    /// `result` of a pass, unless it is a Cancel that would drop changes: then the window stays open and asks. Yes gives
    /// the Cancel; No, Escape and the question's close action return to the window as it was. `open` is the window's open
    /// state as its dialog left it.
    pub(super) fn settle_cancel(
        &mut self,
        ctx: &Context,
        open: &mut bool,
        result: Option<DialogResult<RawDevelopResult>>,
        events: &mut Vec<RawDevelopEvent>,
    ) -> Option<DialogResult<RawDevelopResult>> {
        if let Some(answer) = self.cancel.answer.take() {
            self.cancel.asking = false;
            if answer == Answer::Yes {
                if !self.cancel.skip {
                    *open = false;
                    return Some(DialogResult::Cancel);
                }
                events.push(RawDevelopEvent::StopAskingBeforeCancel);
                self.cancel.closing = true;
                ctx.request_repaint();
                return None;
            }
            self.cancel.skip = false;
        } else if std::mem::take(&mut self.cancel.closing) {
            // Once: a caller may go on showing the closed workspace.
            *open = false;
            return Some(DialogResult::Cancel);
        }
        if matches!(result, Some(DialogResult::Cancel)) && self.cancel.asks && self.changed() {
            self.cancel.asking = true;
            *open = true;
            return None;
        }
        result
    }
}
