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
use super::{Demosaic, RawDevelopEvent, RawDevelopResult, RawDevelopWorkspace, RawFilmItem, RawLabel};

/// What of a photo beside its settings Cancel drops: its stars, label, reject and delete marks, and its demosaic.
type Kept = (u8, Option<RawLabel>, bool, bool, Option<Demosaic>);

fn kept(item: &RawFilmItem) -> Kept {
    (item.rating, item.label, item.rejected, item.delete, item.demosaic)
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
    /// What each photo opened with.
    opened: Vec<Kept>,
    demosaic: Option<Demosaic>,
    /// The question shows.
    asking: bool,
    /// The question's "Don't show again" box.
    skip: bool,
    answer: Option<Answer>,
    /// The next pass closes the window: this one reports that the app is to stop asking, and the events of the pass that
    /// closes a workspace are dropped with it.
    closing: bool,
}

impl CancelGuard {
    /// A guard that asks when `asks`, over the photos as they open.
    pub(super) fn new(asks: bool, photos: &[RawFilmItem], demosaic: Option<Demosaic>) -> Self {
        CancelGuard { asks, opened: photos.iter().map(kept).collect(), demosaic, asking: false, skip: false, answer: None, closing: false }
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
        (0..self.filmstrip.len()).any(|index| self.settings_of(index) != self.opened_of(index))
            || self.filmstrip.iter().zip(&self.cancel.opened).any(|(item, opened)| kept(item) != *opened)
    }

    /// `result` of a pass, unless it is a Cancel that would drop changes: then the window stays open and asks. Yes gives
    /// the Cancel; No, Escape and the question's close action return to the window as it was.
    pub(super) fn settle_cancel(
        &mut self,
        ctx: &Context,
        open: &mut Bind<'_, bool>,
        result: Option<DialogResult<RawDevelopResult>>,
        events: &mut Vec<RawDevelopEvent>,
    ) -> Option<DialogResult<RawDevelopResult>> {
        if let Some(answer) = self.cancel.answer.take() {
            self.cancel.asking = false;
            if answer == Answer::Yes {
                if !self.cancel.skip {
                    set_open(open, false);
                    return Some(DialogResult::Cancel);
                }
                events.push(RawDevelopEvent::StopAskingBeforeCancel);
                self.cancel.closing = true;
                ctx.request_repaint();
                return None;
            }
            self.cancel.skip = false;
        } else if self.cancel.closing {
            set_open(open, false);
            return Some(DialogResult::Cancel);
        }
        if matches!(result, Some(DialogResult::Cancel)) && self.cancel.asks && self.changed() {
            self.cancel.asking = true;
            set_open(open, true);
            return None;
        }
        result
    }
}

/// Writes the window's open state after its dialog has run.
fn set_open(open: &mut Bind<'_, bool>, to: bool) {
    let _ = open.reborrow().apply(&EditEvent::set(Mixed::Same(!to), to, Arc::from(""), None));
}
