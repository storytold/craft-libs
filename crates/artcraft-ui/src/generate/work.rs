//! The picture under way or just finished: its square with what can be done with it, why there is none, and the question
//! about a request whose answer did not arrive.

use craft_behavior::{IconId, Proposal};
use craft_i18n::DateStyle;
use craft_theme::variant::{Tone, Variant};
use craft_ui::buttons::{Button, IconButton, IconButtonShape};
use craft_ui::contract::{Gap, Props as _, RowAlign, Show as _, ShowContainer as _, Sizing, TooltipSpec, clicked};
use craft_ui::display::{EmptyFace, Picture, PictureSize, Progress, Shade, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::list::ThumbAspect;
use craft_ui::notices::{Notice, NoticeAction, NoticeIcon, NoticeLayout};
use craft_ui::primitives::{IconSpec, fit_rect};
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::focus::request_first_in;
use craft_ui::style::{Ink, TypeRole};
use egui::{Rect, Ui, UiBuilder, Vec2, pos2};

use super::view::{FailedBecause, GenerateAction, GenerateView, NotSaved, PictureId, PrivateState, Question, Thumbnail, Work};
use crate::account::{WebPage, credits_text};
use crate::look::{busy, card, with_flat_cards};
use crate::page::browser_link;
use crate::words::ArtCraftWords;

/// The square a picture is made in, and shown in once it is finished: as wide as the panel's content, so nothing under
/// it moves when the picture arrives.
fn square(ui: &mut Ui, words: &ArtCraftWords, picture: Option<&Thumbnail>) {
    let Some(shown) = picture else {
        let side = Env::of(ui).tokens.size.icon.lg;
        Picture::painter(Label::Empty, ThumbAspect::SQUARE, |_, _| ())
            .extent(PictureSize::Fill)
            .empty_face(EmptyFace::Waiting)
            .over(move |cx, rect| {
                cx.icon(Rect::from_center_size(rect.center(), Vec2::splat(side)), &IconSpec::svg(IconId::new("image")).ink(Ink::Muted));
            })
            .show(ui);
        return;
    };
    let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    Picture::painter(words.new_picture.clone(), ThumbAspect::SQUARE, |cx, rect| cx.picture(shown.id(), fit_rect(rect, shown.size()), whole, 0.0))
        .extent(PictureSize::Fill)
        .show(ui);
}

/// The picture being sent or made. It has a percent, a price and buttons once ArtCraft makes it.
pub(crate) fn making(ui: &mut Ui, words: &ArtCraftWords, made: Option<(Option<u8>, u64)>) -> Option<GenerateAction> {
    let mut action = None;
    let env = Env::of(ui);
    Stack::new().fill_width().gap(Gap::Stack).id_salt("work").show(ui, |ui, _| {
        square(ui, words, None);
        let percent = made.and_then(|(percent, _)| percent).map(|percent| percent.min(100));
        Row::new().fill_width().align(RowAlign::SpaceBetween).id_salt("making").show(ui, |ui, _| {
            Text::new(words.making.clone()).role(TypeRole::BodyStrong).show(ui);
            if let Some(percent) = percent {
                Text::new(env.format().percent_value(percent.into(), 0)).show(ui);
            }
        });
        let progress = percent.map_or_else(Progress::indeterminate, |percent| Progress::new(f32::from(percent) / 100.0));
        progress.label(words.making.clone()).sizing(Sizing::FillWidth).show(ui);
        let Some((_, price)) = made else { return };
        let charged = words.charged_at_start.text(price, &env.format().integer(price));
        Text::new(charged).role(TypeRole::Label).shade(Shade::Muted).show(ui);
        Row::new().wrap(true).id_salt("buttons").show(ui, |ui, _| {
            if clicked(&Button::new(words.in_background.clone()).id_salt("background").show(ui)) {
                action = Some(GenerateAction::ContinueInBackground);
            }
            if clicked(&Button::new(words.stop_waiting.clone()).id_salt("stop").show(ui)) {
                action = Some(GenerateAction::StopWaiting);
            }
        });
    });
    action
}

/// The finished picture and what can be done with it.
pub(crate) fn finished(
    ui: &mut Ui,
    words: &ArtCraftWords,
    view: &GenerateView,
    (id, picture): (&PictureId, Option<&Thumbnail>),
    (private, trace): (PrivateState, bool),
) -> Option<GenerateAction> {
    let mut action = None;
    Stack::new().fill_width().gap(Gap::Stack).id_salt("work").show(ui, |ui, _| {
        square(ui, words, picture);
        Row::new().wrap(true).id_salt("buttons").show(ui, |ui, _| {
            let gated = |button: Button<'static>| {
                if view.document_open {
                    return button;
                }
                let why = words.open_document.clone();
                button.enabled(false).description(why.as_str()).tooltip(TooltipSpec::new(why.clone()).disabled_text(why))
            };
            let place = Button::new(words.place.clone()).variant(Variant::PRIMARY).id_salt("place");
            if clicked(&gated(place).show(ui)) {
                action = Some(GenerateAction::Place(id.clone()));
            }
            if trace && clicked(&gated(Button::new(words.place_and_trace.clone()).id_salt("trace")).show(ui)) {
                action = Some(GenerateAction::PlaceAndTrace(id.clone()));
            }
            let folder = IconButton::new(IconId::new("folder_open")).label(words.show_in_folder.clone()).shape(IconButtonShape::Square);
            if clicked(&folder.tooltip(words.show_in_folder.clone()).id_salt("folder").show(ui)) {
                action = Some(GenerateAction::ShowInFolder(id.clone()));
            }
        });
        if private == PrivateState::Failed {
            let again = (words.try_again.clone(), GenerateAction::MakePrivate(id.clone()));
            action = action.take().or(problem(ui, words.not_made_private.clone(), vec![again]));
        }
    });
    action
}

/// A card that says what went wrong, with a button for each of `answers`.
pub(crate) fn problem(ui: &mut Ui, message: impl Into<Label>, mut answers: Vec<(Label, GenerateAction)>) -> Option<GenerateAction> {
    let mut notice = card(Tone::Warn, message).footer_actions().button_actions();
    for (label, _) in &answers {
        notice = notice.action(NoticeAction::new(label.clone()));
    }
    let picked = with_flat_cards(ui, |ui| notice.show(ui)).action?;
    (picked < answers.len()).then(|| answers.swap_remove(picked).1)
}

/// What the card about a finished picture that is not on disk says.
fn not_saved_text(words: &ArtCraftWords, app: &str, why: NotSaved) -> String {
    match why {
        NotSaved::Download | NotSaved::Disk => words.finished_not_saved.as_str().to_owned(),
        NotSaved::Address => words.unknown_address.fill(&[("app", app)]),
    }
}

/// The finished picture `id`, which is not on disk.
pub(crate) fn not_saved(ui: &mut Ui, words: &ArtCraftWords, app: &str, id: &PictureId, why: NotSaved) -> Option<GenerateAction> {
    let other = match why {
        NotSaved::Disk => (words.choose_folder.clone(), GenerateAction::ChooseFolder(id.clone())),
        NotSaved::Download | NotSaved::Address => (words.open_on_website.clone(), GenerateAction::OpenOnWebsite(id.clone())),
    };
    let again = (words.try_download.clone(), GenerateAction::DownloadAgain(id.clone()));
    problem(ui, not_saved_text(words, app, why), vec![again, other])
}

/// The first sentence, which is the title, and the second one.
const fn failed_words(words: &ArtCraftWords, why: FailedBecause) -> (&Label, &Label) {
    match why {
        FailedBecause::Rules => (&words.failed_rules, &words.failed_rules_more),
        FailedBecause::Other => (&words.failed_other, &words.failed_other_more),
        FailedBecause::Refused => (&words.failed_refused, &words.failed_refused_more),
        FailedBecause::NoCredits => (&words.failed_no_credits, &words.failed_no_credits_more),
    }
}

/// What the panel says about the credits of a picture that was not made.
fn charge_text(env: &Env, words: &ArtCraftWords, why: FailedBecause, price: Option<u64>) -> Option<String> {
    match (why, price) {
        (FailedBecause::NoCredits, _) => None,
        (FailedBecause::Refused, _) => Some(words.if_charged.as_str().to_owned()),
        (_, Some(price)) => Some(words.was_charged.fill(&[("credits", &credits_text(env, words, price))])),
        (_, None) => Some(words.was_charged_unknown.as_str().to_owned()),
    }
}

/// Why no picture was made, in the middle of the panel. Try Again takes the focus with `take_focus`.
pub(crate) fn failed(ui: &mut Ui, words: &ArtCraftWords, (why, price): (FailedBecause, Option<u64>), take_focus: bool) -> Option<GenerateAction> {
    let mut action = None;
    let (title, text) = failed_words(words, why);
    let charge = charge_text(&Env::of(ui), words, why, price);
    in_middle(ui, |ui| {
        let warning = NoticeIcon::Custom(IconSpec::svg(IconId::new("warning")));
        let notice = Notice::new(Tone::Neutral, text.clone()).layout(NoticeLayout::Centred).icon(warning).title(title.clone());
        let notice = notice.action(NoticeAction::new(words.try_again.clone()).primary()).id_salt("failed");
        // The text is announced, so the focus goes to the button.
        let ctx = ui.ctx().clone();
        let out = if take_focus { request_first_in(&ctx, || notice.show(ui)).0 } else { notice.show(ui) };
        if out.action.is_some() {
            action = Some(GenerateAction::BackToForm);
        }
        if let Some(charge) = &charge {
            Notice::new(Tone::Neutral, charge.clone()).layout(NoticeLayout::Centred).icon(NoticeIcon::None).id_salt("charge").show(ui);
            Row::new().fill_width().align(RowAlign::Center).id_salt("help").show(ui, |ui, _| {
                if browser_link(ui, WebPage::Help, words.help.clone(), TypeRole::Body, &words.opens_browser) {
                    action = Some(GenerateAction::GetHelp);
                }
            });
        }
    });
    action
}

/// Shows `content` in the middle of the part of the panel that is in view, or from its top when it is higher than that.
pub(crate) fn in_middle(ui: &mut Ui, mut content: impl FnMut(&mut Ui)) {
    let stack = || Stack::new().fill_width().gap(Gap::Section).id_salt("middle");
    let room = ui.available_rect_before_wrap();
    let shown = room.intersect(ui.clip_rect());
    let height = stack().with_changes(ui).measure_in(ui, Proposal::Width(room.width()), |ui, _| content(ui)).y;
    let middle = if shown.is_finite() && shown.height() > 0.0 { shown.center().y } else { room.top() };
    let top = (middle - height / 2.0).max(room.top());
    let at = Rect::from_min_max(pos2(room.left(), top), room.max);
    ui.scope_builder(UiBuilder::new().max_rect(at), |ui| stack().show(ui, |ui, _| content(ui)));
}

/// What the account's balance did around the request.
fn balance_text(env: &Env, words: &ArtCraftWords, question: &Question) -> String {
    let was = env.format().integer(question.balance_was);
    match question.balance_now {
        Some(now) => words.question_balance.fill(&[("was", &was), ("now", &env.format().integer(now))]),
        None => words.question_balance_was.fill(&[("was", &was)]),
    }
}

/// What a search in the account for the picture of `question` came to.
pub(crate) const fn found<'w>(words: &'w ArtCraftWords, question: &Question) -> &'w Label {
    if !question.candidates.is_empty() {
        &words.question_candidates
    } else if question.searched {
        &words.question_none
    } else {
        &words.question_not_read
    }
}

/// The question about a request whose answer did not arrive. `tried` is whether a search ended while it stood.
pub(crate) fn question(ui: &mut Ui, words: &ArtCraftWords, view: &GenerateView, question: &Question, tried: bool) -> Option<GenerateAction> {
    let mut action = None;
    let env = Env::of(ui);
    let id = || question.id.clone();
    Stack::new().fill_width().gap(Gap::Stack).id_salt("work").show(ui, |ui, _| {
        Text::new(words.question_title.clone()).role(TypeRole::BodyStrong).show(ui);
        Text::new(words.question_why.clone()).show(ui);
        Text::new(balance_text(&env, words, question)).show(ui);
        if question.looking {
            busy(ui, words.question_looking.clone());
        }
        if !question.candidates.is_empty() || (!question.looking && (question.searched || tried)) {
            Text::new(found(words, question).clone()).show(ui);
        }
        for candidate in &question.candidates {
            let style = if candidate.at.date == view.today { DateStyle::TIME } else { DateStyle::DATE_TIME };
            let made = words.made_by.fill(&[("when", &env.dates().format(candidate.at, style)), ("model", &candidate.model)]);
            Row::new().fill_width().wrap(true).align(RowAlign::SpaceBetween).id_salt(candidate.key.as_str()).show(ui, |ui, _| {
                Text::new(made.clone()).show(ui);
                if clicked(&Button::new(words.this_is_mine.clone()).description(made.clone()).id_salt("mine").show(ui)) {
                    action = Some(GenerateAction::ThisIsMine { picture: id(), candidate: candidate.key.clone() });
                }
            });
        }
        Text::new(words.if_started.clone()).role(TypeRole::Label).shade(Shade::Muted).show(ui);
        Row::new().wrap(true).id_salt("answers").show(ui, |ui, _| {
            if clicked(&Button::new(words.check_again.clone()).loading(question.looking).id_salt("check").show(ui)) {
                action = Some(GenerateAction::CheckAgain(id()));
            }
            if clicked(&Button::new(words.none_of_these.clone()).id_salt("none").show(ui)) {
                action = Some(GenerateAction::NoneOfThese(id()));
            }
        });
    });
    action
}

/// The picture that `work` names.
pub(crate) const fn picture_of(work: &Work) -> Option<&PictureId> {
    match work {
        Work::Finished { id, .. } | Work::NotSaved { id, .. } => Some(id),
        Work::Unsure(question) => Some(&question.id),
        _ => None,
    }
}

/// What a screen reader is told when `work` begins: only what stops the person, since a notice tells of a picture that is
/// ready.
pub(crate) fn news(env: &Env, words: &ArtCraftWords, app: &str, work: &Work) -> Option<String> {
    match work {
        Work::Failed { why, price } => {
            let (title, text) = failed_words(words, *why);
            let charge = charge_text(env, words, *why, *price);
            let parts = [Some(title.as_str()), Some(text.as_str()), charge.as_deref()];
            Some(parts.into_iter().flatten().collect::<Vec<_>>().join(" "))
        }
        Work::NotSaved { why, .. } => Some(not_saved_text(words, app, *why)),
        Work::Unsure(_) => Some(format!("{} {}", words.question_title.as_str(), words.question_why.as_str())),
        Work::Finished { private: PrivateState::Failed, .. } => Some(words.not_made_private.as_str().to_owned()),
        Work::Idle | Work::Sending | Work::Making { .. } | Work::Finished { .. } => None,
    }
}
