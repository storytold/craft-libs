//! Recent Pictures: the pictures this app made for the account, and what can be done with each.

use craft_behavior::IconId;
use craft_i18n::DateStyle;
use craft_theme::ControlSize;
use craft_theme::variant::Tone;
use craft_ui::buttons::{Button, IconButton, IconButtonShape, Link};
use craft_ui::contract::{Gap, Props as _, RowAlign, Show as _, ShowContainer as _, TooltipSpec, Trigger, clicked};
use craft_ui::display::{Elide, EmptyFace, Icon, Picture, PictureSize, Shade, Spinner, SpinnerSize, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::list::{ThumbAspect, ThumbSize};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::env::{Env, Label};
use craft_ui::style::{Ink, TypeRole};
use egui::{Rect, Ui, Vec2, pos2, vec2};

use super::view::{GenerateAction, GenerateView, PrivateState, RecentPicture, RecentState, Thumbnail, Work};
use crate::look::whole_button;
use crate::page::browser_link;
use crate::words::ArtCraftWords;

/// Shows the list under its heading.
pub(crate) fn recent(ui: &mut Ui, words: &ArtCraftWords, view: &GenerateView) -> Option<GenerateAction> {
    let mut action = None;
    Stack::new().fill_width().gap(Gap::Stack).id_salt("recent").show(ui, |ui, _| {
        Row::new().fill_width().wrap(true).align(RowAlign::SpaceBetween).id_salt("heading").show(ui, |ui, _| {
            Text::new(words.recent.clone()).role(TypeRole::BodyStrong).show(ui);
            if clicked(&Link::new(words.open_folder.clone()).show(ui)) {
                action = Some(GenerateAction::OpenFolder);
            }
        });
        if view.recent.is_empty() {
            Text::new(words.recent_empty.clone()).shade(Shade::Muted).show(ui);
        }
        for picture in &view.recent {
            action = action.take().or(row(ui, words, view, picture));
        }
        if view.unreadable > 0 {
            let count = view.unreadable as u64;
            let text = words.not_listed.text(count, &Env::of(ui).format().integer(count));
            Text::new(text).role(TypeRole::Label).shade(Shade::Muted).show(ui);
        }
        if browser_link(ui, "open library", words.open_library.clone(), TypeRole::Label, &words.opens_browser) {
            action = Some(GenerateAction::OpenLibrary);
        }
    });
    action
}

/// The word of `state`, and whether something went wrong.
fn state_word(state: RecentState, words: &ArtCraftWords) -> (Label, bool) {
    let (word, wrong) = match state {
        RecentState::Making { .. } => (&words.state_making, false),
        RecentState::Ready => (&words.state_ready, false),
        RecentState::Failed => (&words.state_failed, true),
        RecentState::Unsure => (&words.state_unsure, true),
        RecentState::NotDownloaded => (&words.state_not_downloaded, true),
        RecentState::NotSaved => (&words.state_not_saved, true),
        RecentState::FileMissing => (&words.state_file_missing, true),
    };
    (word.clone(), wrong)
}

fn row(ui: &mut Ui, words: &ArtCraftWords, view: &GenerateView, picture: &RecentPicture) -> Option<GenerateAction> {
    let mut action = None;
    let env = Env::of(ui);
    let style = if picture.at.date == view.today { DateStyle::TIME } else { DateStyle::DATE };
    let when = env.dates().format(picture.at, style);
    let made = words.made_by.fill(&[("when", &when), ("model", &picture.model)]);
    let row = Row::new().fill_width().gap(Gap::Item).center_line().align(RowAlign::SpaceBetween);
    row.label(picture.description.clone()).id_salt(picture.id.as_str()).show(ui, |ui, _| {
        thumbnail(ui, picture);
        Stack::new().fill_width().gap(Gap::None).id_salt("texts").show(ui, |ui, _| {
            Text::new(picture.description.clone()).elide(Elide::End).show(ui);
            Text::new(made.clone()).role(TypeRole::Caption).shade(Shade::Muted).elide(Elide::End).show(ui);
            state(ui, words, picture);
        });
        let main = main_action(words, view, picture);
        action = action.take().or(main.show(ui, picture));
        action = action.take().or(more(ui, words, view, picture));
    });
    action
}

/// The picture cropped to a square, a spinner while it is made, or the mark of what went wrong.
fn thumbnail(ui: &mut Ui, picture: &RecentPicture) {
    let size = PictureSize::Thumb(ThumbSize::Large);
    if let Some(shown) = &picture.picture {
        Picture::painter(Label::Empty, ThumbAspect::SQUARE, |cx, rect| cx.picture(shown.id(), rect, square_of(shown), 0.0)).extent(size).show(ui);
        return;
    }
    let (making, icon) = match picture.state {
        RecentState::Making { .. } => (true, None),
        RecentState::Ready => (false, Some("image")),
        _ => (false, Some("warning")),
    };
    let side = Env::of(ui).tokens.size.icon.md;
    let empty = Picture::painter(Label::Empty, ThumbAspect::SQUARE, |_, _| ()).extent(size).empty_face(EmptyFace::Waiting).over(move |cx, rect| {
        if let Some(icon) = icon {
            cx.icon(Rect::from_center_size(rect.center(), Vec2::splat(side)), &IconSpec::svg(IconId::new(icon)).ink(Ink::Muted));
        }
    });
    let at = empty.show(ui).rect;
    if making {
        let mut spinner = Spinner::new().extent(SpinnerSize::Sm).with_changes(ui);
        let size = spinner.measure_in(ui, craft_behavior::Proposal::Ideal);
        spinner.show_at(ui, Rect::from_center_size(at.center(), size));
    }
}

/// The part of the texture that is its middle square.
fn square_of(picture: &Thumbnail) -> Rect {
    let size = picture.size();
    let side = size.min_elem();
    if side.is_nan() || side <= 0.0 {
        return Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    }
    Rect::from_center_size(pos2(0.5, 0.5), vec2(side / size.x, side / size.y))
}

/// The word of where the picture stands, with an icon where no color tells it.
fn state(ui: &mut Ui, words: &ArtCraftWords, picture: &RecentPicture) {
    let (word, wrong) = state_word(picture.state, words);
    let percent = match picture.state {
        RecentState::Making { percent } => percent,
        _ => None,
    };
    let word = match percent {
        Some(percent) => format!("{}, {}", word.as_str(), Env::of(ui).format().percent_value(percent.min(100).into(), 0)).into(),
        None => word,
    };
    Stack::new().fill_width().gap(Gap::None).id_salt("state").show(ui, |ui, _| {
        Row::new().gap(Gap::Tight).id_salt("word").show(ui, |ui, _| {
            if picture.state == RecentState::Ready {
                Icon::new(IconSpec::svg(IconId::new("check")).ink(Ink::Muted)).size(ControlSize::Sm).show(ui);
            }
            let text = Text::new(word.clone()).role(TypeRole::Caption);
            if wrong { text.tone(Tone::Warn) } else { text.shade(Shade::Muted) }.show(ui);
        });
        if picture.private == PrivateState::Failed {
            Text::new(words.state_not_private.clone()).role(TypeRole::Caption).tone(Tone::Warn).show(ui);
        }
    });
}

/// The one action that stands on the row.
enum Main {
    None,
    Place { label: Label, why_not: Option<Label> },
    Download(Label),
}

fn main_action(words: &ArtCraftWords, view: &GenerateView, picture: &RecentPicture) -> Main {
    match picture.state {
        RecentState::Ready => Main::Place { label: words.place.clone(), why_not: (!view.document_open).then(|| words.open_document.clone()) },
        RecentState::NotDownloaded | RecentState::NotSaved => Main::Download(words.try_download.clone()),
        RecentState::FileMissing => Main::Download(words.download_again.clone()),
        RecentState::Making { .. } | RecentState::Failed | RecentState::Unsure => Main::None,
    }
}

impl Main {
    fn show(self, ui: &mut Ui, picture: &RecentPicture) -> Option<GenerateAction> {
        let id = || picture.id.clone();
        match self {
            Main::None => None,
            Main::Place { label, why_not } => {
                let place = || {
                    let place = Button::new(label.clone());
                    match &why_not {
                        Some(why) => place.enabled(false).description(why.as_str()).tooltip(TooltipSpec::new(why.clone()).disabled_text(why.clone())),
                        None => place.description(picture.description.clone()),
                    }
                };
                whole_button(ui, "place", place).then(|| GenerateAction::Place(id()))
            }
            Main::Download(label) => {
                let again = IconButton::new(IconId::new("refresh")).label(label.clone()).shape(IconButtonShape::Square).tooltip(label);
                let again = again.id_salt("download").description(picture.description.clone());
                clicked(&again.show(ui)).then(|| GenerateAction::DownloadAgain(id()))
            }
        }
    }
}

/// The menu of every other action.
fn more(ui: &mut Ui, words: &ArtCraftWords, view: &GenerateView, picture: &RecentPicture) -> Option<GenerateAction> {
    let others = others(words, view, picture);
    if others.is_empty() {
        return None;
    }
    let label = words.more_actions.clone();
    let opener = IconButton::new(IconId::new("more")).label(label.clone()).shape(IconButtonShape::Square).tooltip(label.clone());
    let opener = opener.id_salt("more").description(picture.description.clone()).show(ui);
    let mut action = None;
    Menu::new(label).id_salt("menu").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
        for (label, does) in others.clone() {
            let mut item = MenuItem::new(label);
            if matches!(does, GenerateAction::PlaceAndTrace(_)) && !view.document_open {
                item = item.disabled_reason(words.open_document.clone());
            }
            if matches!(does, GenerateAction::Remove(_)) {
                item = item.tooltip(words.file_stays.clone());
            }
            if matches!(does, GenerateAction::OpenOnWebsite(_)) {
                item = item.tooltip(words.opens_browser.clone());
            }
            if item.show(ui).ran {
                action = Some(does);
            }
        }
    });
    action
}

/// The actions of the picture's menu, in order.
fn others(words: &ArtCraftWords, view: &GenerateView, picture: &RecentPicture) -> Vec<(Label, GenerateAction)> {
    let id = || picture.id.clone();
    let remove = || (words.remove_from_list.clone(), GenerateAction::Remove(id()));
    let website = || (words.open_on_website.clone(), GenerateAction::OpenOnWebsite(id()));
    let mut others = match picture.state {
        // The app waits for one picture, and others can still be under way.
        RecentState::Making { .. } => {
            let waits = matches!(&view.work, Work::Making { id, .. } if *id == picture.id);
            waits.then(|| (words.stop_waiting.clone(), GenerateAction::StopWaiting)).into_iter().collect()
        }
        RecentState::Ready => {
            let trace = view.can_trace.then(|| (words.place_and_trace.clone(), GenerateAction::PlaceAndTrace(id())));
            trace.into_iter().chain([(words.show_in_folder.clone(), GenerateAction::ShowInFolder(id())), remove()]).collect()
        }
        RecentState::Failed => vec![(words.try_again.clone(), GenerateAction::TryAgain(id())), remove()],
        RecentState::Unsure => vec![(words.answer_question.clone(), GenerateAction::AnswerQuestion(id()))],
        RecentState::NotDownloaded | RecentState::FileMissing => vec![website(), remove()],
        RecentState::NotSaved => vec![(words.choose_folder.clone(), GenerateAction::ChooseFolder(id())), website(), remove()],
    };
    if picture.private == PrivateState::Failed {
        others.insert(0, (words.make_private.clone(), GenerateAction::MakePrivate(id())));
    }
    others
}
