//! Stories of the notices family.

use super::{
    Notice, NoticeAction, NoticeCenter, NoticeIcon, NoticeLayout, PostedNotice, SaveResult, SettingsLoad, SettingsNoticeState, SettingsNotices,
    ToastStack,
};
use crate::buttons::Button;
use crate::contract::{Politeness, Props as _, Show as _, ShowContainer as _, clicked};
use crate::display::{Shade, Text};
use crate::layout_components::Stack;
use crate::primitives::IconSpec;
use crate::runtime::commands::{CommandState, CommandStates};
use crate::runtime::env::{Label, WindowKey};
use crate::runtime::toast;
use crate::testing::{Drive, StoryData, StoryOutput, stage, story};
use craft_behavior::IconId;
use craft_theme::variant::Tone;
use egui::Ui;

#[story(Notice<'static>, covers = [Default])]
fn notice(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Notice::new(Tone::Info, "The file will be saved in the new format the next time you save.")
        .title("Format changed")
        .action(NoticeAction::new("Undo"))
        .dismiss()
        .announce(Politeness::Polite)
        .show(ui)
        .into()
}

#[story(Notice<'static>, covers = [], drive = Drive::Never)]
fn notice_warning(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Notice::new(Tone::Warn, "ICO is limited to 256 by 256 pixels.").show(ui).into()
}

#[story(Notice<'static>, covers = [], drive = Drive::Never)]
fn notice_bar(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Notice::new(Tone::Info, "This document contains fillable fields.")
        .layout(NoticeLayout::Bar)
        .action(NoticeAction::new("Hide highlights"))
        .show(ui)
        .into()
}

#[story(Notice<'static>, covers = [], drive = Drive::Never)]
fn notice_error(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Notice::new(Tone::Bad, "The export failed because the disk is full.").announce(Politeness::Assertive).show(ui).into()
}

#[story(Notice<'static>, covers = [], drive = Drive::Never)]
fn notice_neutral(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Notice::new(Tone::Neutral, "Applies at the next launch.").title("Colour management").show(ui).into()
}

#[story(Notice<'static>, covers = [], drive = Drive::Never)]
fn notice_card(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Notice::new(Tone::Good, "poster.png was saved to Pictures.")
        .layout(NoticeLayout::Card)
        .title("Exported")
        .action(NoticeAction::new("Show in folder"))
        .dismiss()
        .show(ui)
        .into()
}

/// Cards inside a panel (`NoticeCardLook::Flat`): a warning with its action and a neutral card, with no shadow.
#[story(Notice<'static>, covers = [], drive = Drive::Never)]
fn notice_card_flat(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    crate::runtime::env::with_env(
        ui,
        |overrides| {
            overrides.values.set(super::NoticeCardLook::Flat);
        },
        |ui| {
            let shown = Stack::new().fill_width().show(ui, |ui, _| {
                Notice::new(Tone::Warn, "This picture costs 5 credits and you have 3.")
                    .layout(NoticeLayout::Card)
                    .button_actions()
                    .action(NoticeAction::new("Get more"))
                    .id_salt("warning")
                    .show(ui);
                Notice::new(Tone::Neutral, "The pictures you make appear here.").layout(NoticeLayout::Card).dismiss().id_salt("neutral").show(ui);
            });
            shown.into()
        },
    )
}

/// A panel's quiet one-line note: the clock glyph, the message and a disabled action that says why. The title and the
/// reasons show in the line's tooltip.
#[story(Notice<'static>, covers = [], drive = Drive::Never)]
fn notice_line(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Notice::new(Tone::Warn, "Ambient occlusion map out of date")
        .layout(NoticeLayout::Line)
        .icon(NoticeIcon::Custom(IconSpec::svg(IconId::new("clock"))))
        .title("Bake needed")
        .lines(["The mesh changed since the last bake.", "The cage distance changed."])
        .action(NoticeAction::new("Bake").disabled_reason("A bake is already running"))
        .show(ui)
        .into()
}

/// The no-document screen: icon, title, description, two actions and a drop hint under them.
#[story(Notice<'static>, covers = [], drive = Drive::Never)]
fn notice_centred(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Notice::new(Tone::Neutral, "Create a new document or open an existing file.")
        .layout(NoticeLayout::Centred)
        .icon(NoticeIcon::Custom(IconSpec::svg(IconId::new("image"))))
        .title("No document")
        .action(NoticeAction::new("New Document\u{2026}"))
        .action(NoticeAction::new("Open\u{2026}"))
        .content(Text::new("Drop an image here to open it").shade(Shade::Muted), |_| {})
        .show(ui)
        .into()
}

/// An empty state whose actions stand one under the other, as wide as the widest (`CentredActions::Column`,
/// FilmCraft's).
#[story(Notice<'static>, covers = [], drive = Drive::Never)]
fn notice_centred_actions_column(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Notice::new(Tone::Neutral, "Create a caption track or import a caption file.")
        .layout(NoticeLayout::Centred)
        .centred_actions(super::CentredActions::Column)
        .icon(NoticeIcon::Custom(IconSpec::svg(IconId::new("image"))))
        .title("Add captions")
        .action(NoticeAction::new("Create new caption track"))
        .action(NoticeAction::new("Import captions file\u{2026}"))
        .show(ui)
        .into()
}

/// A feature's empty state (`EmptyStateLook::Feature`, set at the app's root; FilmCraft's): a larger picture, the
/// title in the heading role and wider buttons.
#[story(Notice<'static>, covers = [], drive = Drive::Never, title = "Feature empty state")]
fn notice_centred_feature(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    crate::runtime::env::with_env(
        ui,
        |overrides| {
            overrides.values.set(super::EmptyStateLook::Feature);
        },
        |ui| {
            Notice::new(Tone::Neutral, "Create a caption track or import a caption file.")
                .layout(NoticeLayout::Centred)
                .centred_actions(super::CentredActions::Column)
                .icon(NoticeIcon::Custom(IconSpec::svg(IconId::new("image"))))
                .title("Add captions")
                .action(NoticeAction::new("Create new caption track"))
                .action(NoticeAction::new("Import captions file\u{2026}"))
                .show(ui)
                .into()
        },
    )
}

/// The command shown unavailable in the notice story.
#[derive(Clone, Copy, Debug, PartialEq, Eq, craft_ui_macros::CommandSet)]
#[command(prefix = "noticeStory", story)]
#[non_exhaustive]
pub(crate) enum NoticeStoryCommand {
    /// Generates content for an open document.
    #[command(label = "Generate")]
    Generate,
}

fn notice_command_states(states: &mut CommandStates) {
    states.set(NoticeStoryCommand::Generate, CommandState::new().enabled(false).hint("Open a document first"));
}

#[story(Notice<'static>, covers = [], drive = Drive::Never, commands = notice_command_states)]
fn notice_command_action_disabled(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Notice::new(Tone::Neutral, "Generate content for the document.")
        .layout(NoticeLayout::Centred)
        .action(NoticeAction::command(NoticeStoryCommand::Generate))
        .show(ui)
        .into()
}

/// An app's start screen: the brand title with its byline, a description, two actions, a drop hint and a footer.
#[story(Notice<'static>, covers = [], drive = Drive::Never)]
fn notice_brand(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Notice::new(Tone::Neutral, "Create a new document or open an existing file.")
        .layout(NoticeLayout::Centred)
        .icon(NoticeIcon::None)
        .title("Sample App")
        .brand("open source")
        .action(NoticeAction::new("New Document\u{2026}"))
        .action(NoticeAction::new("Open\u{2026}"))
        .content(Text::new("Drop an image here to open it").shade(Shade::Muted), |_| {})
        .content(Text::new("No recent files").shade(Shade::Muted), |_| {})
        .show(ui)
        .into()
}

#[story(SettingsNotices, covers = [], drive = Drive::Never)]
fn settings_notices(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let mut state = SettingsNoticeState::new();
    state.loaded(ui.ctx(), &SettingsLoad::new().reset(vec!["interface.uiScale".to_owned(), "tools.brushSize".to_owned()]));
    for _ in 0..3 {
        state.ticked(ui.ctx(), &SaveResult::Failed("disk full".to_owned()));
    }
    SettingsNotices::new(&state).app("Studio").show(ui);
    Text::new("Preferences").show(ui).into()
}

/// Three notices in the bottom corner of the story's stage: a neutral one, a warning with Don't Show Again and an
/// error. They stay until closed, and come back once all are closed.
#[story(NoticeCenter, covers = [], drive = Drive::Never)]
fn notice_center(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let ctx = ui.ctx().clone();
    let window = WindowKey::new("notice-center-story");
    let center = NoticeCenter::new().window(window.clone());
    if toast::cards(&ctx, &window).is_empty() {
        center.enqueue(PostedNotice::new("Pasted from the clipboard").sticky());
        let warning = PostedNotice::new("Profile mismatch").lines(vec!["The document uses its own profile.".to_owned()]).tone(Tone::Warn);
        center.enqueue(warning.dismiss_key("profile-mismatch".to_owned()).sticky());
        let error = PostedNotice::new("Couldn't save the document").lines(vec!["The disk is full.".to_owned()]).tone(Tone::Bad);
        center.enqueue(error.sticky());
    }
    let output = center.show(ui);
    let area = stage(ui);
    ToastStack::show(ui, &window, area);
    output.into()
}

#[story(NoticeCenter, covers = [], drive = Drive::Never)]
fn notice_center_keyed(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let ctx = ui.ctx().clone();
    let window = WindowKey::new("notice-center-keyed-story");
    if toast::cards(&ctx, &window).is_empty() {
        let notice = PostedNotice::new("Settings restored").action("Review").automation_key("settings.notice").action_key("review").sticky();
        let _ = NoticeCenter::new().window(window.clone()).post(&ctx, &notice, &[]);
    }
    let area = stage(ui);
    ToastStack::show(ui, &window, area);
    NoticeCenter::new().window(window).show(ui).into()
}

/// A notice with a title, a message, its own action and Don't Show Again in the bottom corner of the story's stage. It
/// stays until closed, and comes back once closed.
#[story(NoticeCenter, covers = [], drive = Drive::Never)]
fn notice_center_with_message(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let ctx = ui.ctx().clone();
    let window = WindowKey::new("notice-center-message-story");
    let center = NoticeCenter::new().window(window.clone());
    if toast::cards(&ctx, &window).is_empty() {
        let notice = PostedNotice::new("Form submitted")
            .message("The server accepted all 12 fields.")
            .action("Show Response")
            .tone(Tone::Good)
            .dismiss_key("form-submitted".to_owned())
            .sticky();
        center.enqueue(notice);
    }
    let output = center.show(ui);
    let area = stage(ui);
    ToastStack::show(ui, &window, area);
    output.into()
}

/// A decision notice (`PostedNotice::card`) in the bottom corner of the story's stage: a floating card with its action
/// and Close as buttons. It stays until closed, and comes back once closed.
#[story(NoticeCenter, covers = [], drive = Drive::Never)]
fn notice_center_decision(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let ctx = ui.ctx().clone();
    let window = WindowKey::new("notice-center-decision-story");
    if toast::cards(&ctx, &window).is_empty() {
        let notice = PostedNotice::new("Safe graphics mode")
            .card()
            .message("An earlier start failed with the default graphics.")
            .action("Use Default Graphics")
            .sticky();
        let _ = NoticeCenter::new().window(window.clone()).post(&ctx, &notice, &[]);
    }
    let area = stage(ui);
    ToastStack::show(ui, &window, area);
    NoticeCenter::new().window(window).show(ui).into()
}

/// A neutral toast, a warning with ten lines and an error in the bottom corner of the story's stage.
#[story(ToastStack, covers = [], drive = Drive::Never)]
fn toast_stack(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let ctx = ui.ctx().clone();
    let window = WindowKey::new("toast-stack-story");
    if toast::cards(&ctx, &window).is_empty() {
        let lines = (1..=10).map(|n| format!("Warning {n}"));
        toast::post(&ctx, &window, toast::Toast::new(Label::Empty).title("Pasted from the clipboard").timeout(None));
        toast::post(&ctx, &window, toast::Toast::new(Label::Empty).title("Opened with 10 warnings").lines(lines).tone(Tone::Warn).timeout(None));
        let error = toast::Toast::new(Label::Empty).title("Couldn't save the document").lines(["The disk is full."]).tone(Tone::Bad);
        toast::post(&ctx, &window, error.timeout(None));
    }
    let area = stage(ui);
    ToastStack::show(ui, &window, area);
    Text::new("Toasts").show(ui).into()
}

/// A plain toast in the bottom corner of the story's stage; the button posts a progress card with Cancel under it,
/// and Cancel ends that card.
#[story(ToastStack, covers = [], drive = Drive::Never)]
fn toast_stack_progress(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let ctx = ui.ctx().clone();
    let window = WindowKey::new("toast-stack-progress-story");
    let cards = toast::cards(&ctx, &window);
    if cards.is_empty() {
        toast::post(&ctx, &window, toast::Toast::new(Label::Empty).title("Pasted from the clipboard").timeout(None));
    }
    let running = cards.iter().any(|card| card.toast.progress.is_some());
    if clicked(&Button::new("Export").show(ui)) && !running {
        let job = toast::Toast::new("Page 3 of 8").title("Exporting poster.pdf").progress(0.375).action(toast::ToastAction::new("Cancel"));
        toast::post(&ctx, &window, job);
    }
    let area = stage(ui);
    ToastStack::show(ui, &window, area);
    Text::new("Toasts").show(ui).into()
}
