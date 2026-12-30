//! What the library panel remembers between passes: the selected picture, the small pictures, what was announced and
//! where the focus was.

use craft_behavior::Selection;
use craft_i18n::DateStyle;
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::focus::has_any;
use craft_ui::runtime::frame::request_repaint;
use craft_ui::runtime::keys::escape_mods;
use craft_ui::runtime::overlay::covered_by_modal;
use egui::Ui;

use super::small::{SmallPicture, SmallPictures};
use super::view::{
    LibraryAction, LibraryPicture, LibraryPictureId, LibraryPlacing, LibraryShown, LibraryStage, LibraryTrouble, LibraryView, PlaceProblem,
};
use super::words::LibraryWords;
use crate::account::{Account, AccountName, short};

/// How many passes later a lost focus still counts as lost from the panel: the focus leaves a closing dialog in a pass or
/// two.
const SOON: u64 = 3;

/// The state of a [`LibraryPanel`](crate::LibraryPanel) that the app keeps: the selected picture and the small pictures.
/// It is emptied when the panel is shown after the person signed out, another account signed in, or the computer's
/// password storage was locked. While the panel is hidden, [`follow_account`](LibraryState::follow_account) does that.
///
/// After each pass, load what [`take_wanted`](LibraryState::take_wanted) lists and answer each one with
/// [`give`](LibraryState::give).
#[derive(Clone, Debug, Default)]
pub struct LibraryState {
    /// The account the rest is about.
    account: Option<AccountName>,
    pub(crate) selection: Selection<LibraryPictureId>,
    pub(crate) small: SmallPictures,
    told: Told,
    /// How the last placing ended, once that is no longer shown because the person moved on.
    past: Option<LibraryPlacing>,
    /// The last pass in which a control of the panel had the focus, with its ring.
    held: Option<u64>,
    /// The control that had the focus is gone: another one takes it.
    refocus: bool,
}

/// What a screen reader was told.
#[derive(Clone, Debug, Default)]
struct Told {
    /// How many pictures there were before the reading under way.
    reading: Option<usize>,
    /// What stands in place of the list or under it.
    trouble: Option<String>,
    offline: bool,
    folder_gone: bool,
    placing: LibraryPlacing,
    /// How many pictures of the list could not be read.
    unreadable: usize,
}

impl LibraryState {
    /// Nothing selected and no small pictures.
    pub fn new() -> Self {
        LibraryState::default()
    }

    /// The selected picture.
    pub fn selected(&self) -> Option<&LibraryPictureId> {
        self.selection.items.first()
    }

    /// The pictures whose tiles are in view and have no small version yet. Each one is listed once, until
    /// [`give`](LibraryState::give) or [`forget`](LibraryState::forget) is called for it. Pictures in the WebP format are
    /// never listed.
    #[must_use]
    pub fn take_wanted(&mut self) -> Vec<LibraryPictureId> {
        self.small.take_wanted()
    }

    /// Gives the small version of the picture `id`, which [`take_wanted`](LibraryState::take_wanted) listed. One that is
    /// not awaited is not kept: it was loaded for an account that is no longer signed in. The panel keeps 200, or as many
    /// as there are tiles in view when that is more. The ones that have been out of view the longest go first.
    pub fn give(&mut self, id: LibraryPictureId, picture: SmallPicture) {
        self.small.give(id, picture);
    }

    /// Tells the panel that the app stopped loading the small version of `id`. It is listed again when its tile is in view.
    pub fn forget(&mut self, id: &LibraryPictureId) {
        self.small.forget(id);
    }

    /// Empties the state when `account` is not the signed-in account it is about. The panel calls it in each pass. Call it
    /// when the account changes while the panel is hidden: until then the state holds the small pictures of the last
    /// account, and [`take_wanted`](LibraryState::take_wanted) can list pictures of that account.
    pub fn follow_account(&mut self, account: &Account) {
        let name = account.signed_in().map(|signed_in| &signed_in.name);
        if name != self.account.as_ref() {
            let (held, refocus) = (self.held, self.refocus);
            *self = LibraryState { account: name.cloned(), held, refocus, ..LibraryState::default() };
        }
    }

    /// Follows `view` and gives what there is to announce.
    pub(crate) fn follow(&mut self, env: &Env, words: &LibraryWords, view: &LibraryView) -> Vec<String> {
        if self.selected().is_some_and(|id| view.picture(id).is_none()) {
            self.selection = Selection::default();
        }
        if self.past.as_ref() != Some(&view.placing) {
            self.past = None;
        }
        // A problem with a picture that is not the selected one is said with that picture's name.
        let other = match &view.placing {
            LibraryPlacing::Problem(id, _) if self.selected() != Some(id) => Some(short(&name_of(env, words, view.picture(id)))),
            _ => None,
        };
        let told = &mut self.told;
        let mut say = Vec::new();
        if view.folder_gone && !told.folder_gone {
            say.push(words.folder_gone.as_str().to_owned());
        }
        told.folder_gone = view.folder_gone;
        match view.stage {
            LibraryStage::Loading => (told.reading, told.unreadable) = (Some(0), 0),
            LibraryStage::LoadingMore => {
                told.reading.get_or_insert(view.pictures.len());
            }
            LibraryStage::More | LibraryStage::Complete => {
                if let Some(before) = told.reading.take() {
                    say.extend(arrived(env, words, view, before));
                    if view.unreadable > told.unreadable {
                        say.push(unreadable_text(env, words, view.unreadable));
                    }
                }
                told.unreadable = view.unreadable;
            }
            LibraryStage::Failed(_) | LibraryStage::MoreFailed(_) => told.reading = None,
        }
        let trouble = list_trouble(words, view).map(str::to_owned);
        if trouble != told.trouble {
            say.extend(trouble.clone());
            told.trouble = trouble;
        }
        let offline = view.offline && !view.pictures.is_empty();
        if offline && !told.offline {
            say.push(words.offline_place.as_str().to_owned());
        }
        told.offline = offline;
        if view.placing != told.placing {
            told.placing = view.placing.clone();
            say.extend(match &view.placing {
                LibraryPlacing::Placed(_) => Some(words.placed.as_str().to_owned()),
                LibraryPlacing::Problem(_, problem) => {
                    let text = problem_text(words, *problem);
                    Some(other.map_or_else(|| text.to_owned(), |name| format!("{name}\n{text}")))
                }
                LibraryPlacing::No | LibraryPlacing::Downloading(_) => None,
            });
        }
        say
    }

    /// What the panel says about the last placing. The message of one that ended goes when the person selects another
    /// picture, lists others or presses Refresh. A problem is shown whichever picture is selected, and a success with its picture only.
    pub(crate) fn placing<'v>(&self, view: &'v LibraryView) -> &'v LibraryPlacing {
        let shown = match &view.placing {
            LibraryPlacing::No | LibraryPlacing::Downloading(_) => true,
            LibraryPlacing::Placed(id) => self.past.is_none() && self.selected() == Some(id),
            LibraryPlacing::Problem(..) => self.past.is_none(),
        };
        if shown { &view.placing } else { &LibraryPlacing::No }
    }

    /// The person moved on: how the last placing ended is no longer shown.
    pub(crate) fn moved_on(&mut self, view: &LibraryView) {
        if matches!(view.placing, LibraryPlacing::Placed(_) | LibraryPlacing::Problem(..)) {
            self.past = Some(view.placing.clone());
        }
    }

    /// Follows what the person asked for. How it ends is news, also when it ends as the last time or before the next pass.
    pub(crate) fn asked_for(&mut self, action: &LibraryAction, view: &LibraryView) {
        match action {
            LibraryAction::Refresh | LibraryAction::Show(_) => {
                (self.told.reading, self.told.unreadable, self.told.trouble) = (Some(0), 0, None);
                self.told.folder_gone = false;
                self.moved_on(view);
                if *action == LibraryAction::Refresh {
                    self.small.retry_failed();
                }
            }
            LibraryAction::LoadMore => (self.told.reading, self.told.trouble) = (Some(view.pictures.len()), None),
            LibraryAction::Place(_) => (self.past, self.told.placing) = (None, LibraryPlacing::No),
            _ => {}
        }
    }

    /// Whether another control takes the focus of one that is gone. It is asked once.
    pub(crate) fn take_refocus(&mut self) -> bool {
        std::mem::take(&mut self.refocus)
    }

    /// Follows the focus: when the control that had it goes, another control of the panel takes it. `focused` is the focus
    /// in the panel, with whether its ring shows. Focus the person moved elsewhere stays there.
    pub(crate) fn follow_focus(&mut self, ui: &Ui, focused: Option<bool>) {
        let ctx = ui.ctx();
        let pass = ctx.cumulative_pass_nr();
        // Escape gives the keyboard back to the document.
        if escape_mods(ctx).is_some() {
            self.held = None;
            return;
        }
        if let Some(ring) = focused {
            self.held = ring.then_some(pass);
            return;
        }
        let Some(last) = self.held else { return };
        if covered_by_modal(ctx) {
            self.held = Some(pass);
            return;
        }
        let moved = ui.input(|input| input.pointer.any_down() || input.pointer.any_released());
        if moved || pass.saturating_sub(last) > SOON {
            self.held = None;
            return;
        }
        // A control that is gone holds the focus until the pass ends.
        if !has_any(ctx) {
            (self.held, self.refocus) = (None, true);
        }
        request_repaint(ctx);
    }
}

/// The name of `picture`: its title, or when it was made.
pub(crate) fn name_of(env: &Env, words: &LibraryWords, picture: Option<&LibraryPicture>) -> String {
    match picture.map(|picture| (&picture.title, picture.made)) {
        Some((Some(title), _)) => title.clone(),
        Some((None, Some(made))) => words.picture_made.fill(&[("when", &env.dates().format(made, DateStyle::DATE_TIME))]),
        Some((None, None)) | None => words.picture.as_str().to_owned(),
    }
}

/// What a screen reader is told when the reading of pictures that began with `before` of them ended well. A list that has
/// only pictures that could not be read is not called empty.
fn arrived(env: &Env, words: &LibraryWords, view: &LibraryView, before: usize) -> Option<String> {
    if !view.pictures.is_empty() {
        let count = view.pictures.len().saturating_sub(before) as u64;
        return Some(words.loaded.text(count, &env.format().integer(count)));
    }
    if view.stage != LibraryStage::Complete {
        return Some(words.none_so_far.as_str().to_owned());
    }
    if view.unreadable > 0 {
        return None;
    }
    let (title, more) = empty_text(words, &view.shown);
    Some(more.map_or_else(|| title.as_str().to_owned(), |more| format!("{} {}", title.as_str(), more.as_str())))
}

/// How many pictures of the list could not be read.
pub(crate) fn unreadable_text(env: &Env, words: &LibraryWords, count: usize) -> String {
    let count = count as u64;
    words.left_out.text(count, &env.format().integer(count))
}

/// What the panel says about a list without pictures: its title and the rest.
pub(crate) const fn empty_text<'w>(words: &'w LibraryWords, shown: &LibraryShown) -> (&'w Label, Option<&'w Label>) {
    match shown {
        LibraryShown::AllPictures => (&words.empty, Some(&words.empty_more)),
        LibraryShown::NotInFolder => (&words.empty_outside, None),
        LibraryShown::Folder(_) => (&words.empty_folder, Some(&words.empty_folder_more)),
    }
}

/// What went wrong with the reading of the list.
pub(crate) fn list_trouble<'w>(words: &'w LibraryWords, view: &LibraryView) -> Option<&'w str> {
    if view.needs_connection() {
        return Some(words.offline.as_str());
    }
    let text = match view.stage {
        LibraryStage::Failed(LibraryTrouble::Failed) => &words.failed,
        LibraryStage::MoreFailed(LibraryTrouble::Failed) => &words.more_failed,
        LibraryStage::Failed(LibraryTrouble::Busy) | LibraryStage::MoreFailed(LibraryTrouble::Busy) => &words.busy,
        LibraryStage::Loading | LibraryStage::More | LibraryStage::LoadingMore | LibraryStage::Complete => return None,
    };
    Some(text.as_str())
}

/// Why a picture was not placed.
pub(crate) fn problem_text(words: &LibraryWords, problem: PlaceProblem) -> &str {
    let text = match problem {
        PlaceProblem::DocumentChanged => &words.document_changed,
        PlaceProblem::Gone => &words.gone,
        PlaceProblem::TooLarge => &words.too_large,
        PlaceProblem::Unreadable => &words.unreadable,
        PlaceProblem::NotDownloaded => &words.not_downloaded,
    };
    text.as_str()
}
