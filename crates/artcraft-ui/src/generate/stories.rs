//! Stories of the picture panel and its dialogs. The names, models, prices and pictures are made up.

use craft_i18n::{CalendarDate, DateTime};
use craft_ui::dialog::stories::hosted;
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::{Color32, ColorImage, TextureOptions, Ui};

use super::{
    CreditNews, Draft, FailedBecause, GeneratePanel, GenerateView, ModelChoice, ModelKey, Models, NewTryDialog, NotSaved, PermissionRow,
    PermissionShown, PictureId, Price, PrivateState, Question, QuestionRow, QuitDialog, Reach, RecentPicture, RecentState, RecordTrouble, SendDialog,
    ShapeKey, SizeKey, StopWaitingDialog, Thumbnail, Work,
};
use crate::stories::{APP, in_long_words, last_known, long_name, mira};
use crate::{Account, AccountName, AccountNotices, Balance, SignedIn, SignedOut};

/// The colors of a painted landscape: the top and the bottom of its sky, its sun, and its hills from far to near.
type Scene = ([u8; 3], [u8; 3], [u8; 3], [[u8; 3]; 3]);

const DUSK: Scene = ([247, 178, 103], [250, 222, 170], [255, 247, 224], [[214, 110, 78], [152, 84, 74], [92, 106, 58]]);
const FOG: Scene = ([112, 141, 168], [208, 221, 228], [250, 244, 214], [[136, 164, 178], [84, 116, 136], [44, 72, 94]]);
const DAWN: Scene = ([244, 158, 178], [252, 214, 206], [255, 255, 250], [[176, 122, 176], [122, 90, 156], [76, 62, 124]]);

/// Paints `scene` at `width` by `height` pixels.
fn paint((top, bottom, sun, hills): Scene, width: usize, height: usize) -> ColorImage {
    let blend =
        |a: [u8; 3], b: [u8; 3], at: f32| Color32::from_rgb(a[0], a[1], a[2]).lerp_to_gamma(Color32::from_rgb(b[0], b[1], b[2]), at.clamp(0.0, 1.0));
    let mut pixels = Vec::with_capacity(width * height);
    for row in 0..height {
        for column in 0..width {
            let (x, y) = (column as f32 / height as f32, row as f32 / height as f32);
            let mut color = blend(top, bottom, y * 1.4);
            let from_sun = (x - 0.68).hypot(y - 0.3);
            color = color.lerp_to_gamma(Color32::from_rgb(sun[0], sun[1], sun[2]), ((0.13 - from_sun) * height as f32).clamp(0.0, 1.0));
            for (at, hill) in hills.into_iter().enumerate() {
                let near = at as f32;
                let line = 0.56 + near * 0.14 + 0.07 * (x * (4.0 + near * 1.7) + near * 2.1).sin() + 0.02 * (x * 13.0 + near).cos();
                color = color.lerp_to_gamma(Color32::from_rgb(hill[0], hill[1], hill[2]), ((y - line) * height as f32).clamp(0.0, 1.0));
            }
            pixels.push(color);
        }
    }
    ColorImage::new([width, height], pixels)
}

/// The textures of the stories: three square pictures and a wide one.
#[derive(Clone)]
struct Pictures([Thumbnail; 4]);

impl Pictures {
    fn new(ui: &Ui) -> Self {
        let load = |name: &str, scene, width| Thumbnail::new(ui.ctx().load_texture(name, paint(scene, width, 360), TextureOptions::LINEAR));
        Pictures([load("dusk", DUSK, 360), load("fog", FOG, 360), load("dawn", DAWN, 360), load("wide", DUSK, 640)])
    }
}

const fn day(day: u8) -> CalendarDate {
    CalendarDate { year: 2026, month: 12, day }
}

const fn at(date: CalendarDate, hour: u8, minute: u8) -> DateTime {
    DateTime { date, hour, minute, second: 0 }
}

fn model(key: &str, name: &str) -> ModelChoice {
    let shapes = ["square", "3:2", "2:3", "16:9", "9:16"].map(ShapeKey::new).to_vec();
    ModelChoice::new(ModelKey::new(key), name, shapes, ["1K", "2K", "4K"].map(SizeKey::new).to_vec(), 2000)
}

fn draft() -> Draft {
    Draft {
        description: "A red fox asleep in tall grass".to_owned(),
        model: Some(ModelKey::new("sample")),
        shape: Some(ShapeKey::new("square")),
        size: Some(SizeKey::new("1K")),
    }
}

fn recent(pictures: &Pictures) -> Vec<RecentPicture> {
    let picture =
        |id: &str, text: &str, hour, minute, state| RecentPicture::new(PictureId::new(id), text, "Sample Model", at(day(14), hour, minute), state);
    let [dusk, fog, dawn, _] = &pictures.0;
    vec![
        picture("1", "A lighthouse in fog", 10, 42, RecentState::Ready).picture(fog.clone()).private(PrivateState::Private),
        picture("2", "A paper boat", 10, 15, RecentState::NotDownloaded).private(PrivateState::Private),
        picture("3", "Pink hills at dawn", 9, 58, RecentState::Ready).picture(dawn.clone()).private(PrivateState::Private),
        RecentPicture::new(PictureId::new("4"), "Evening light over a quiet valley", "Sample Model", at(day(12), 18, 31), RecentState::Ready)
            .picture(dusk.clone())
            .private(PrivateState::Private),
    ]
}

/// The panel with the form filled in, a price and some pictures.
fn ready(pictures: &Pictures) -> GenerateView {
    GenerateView {
        models: Models::Ready(vec![model("sample", "Sample Model"), model("second", "Second Sample Model")]),
        price: Price::Known(5),
        recent: recent(pictures),
        ..GenerateView::new(day(14))
    }
}

/// Shows the panel of `account` over `draft` with what `change` makes of a panel that is ready.
fn panel(
    ui: &mut Ui,
    data: &mut StoryData,
    account: Option<Account>,
    draft: Draft,
    change: impl FnOnce(&mut GenerateView, &Pictures),
) -> StoryOutput {
    let Some(account) = account else { return StoryOutput::default() };
    let pictures = data.note::<Option<Pictures>>("pictures", None).get_or_insert_with(|| Pictures::new(ui)).clone();
    let mut view = ready(&pictures);
    change(&mut view, &pictures);
    let (draft, notices) = data.note("panel", (draft, AccountNotices::new()));
    let action = GeneratePanel::new(APP, &account, &view, draft, notices).show(ui);
    StoryOutput { clicked: action.is_some(), ..StoryOutput::default() }
}

fn with(ui: &mut Ui, data: &mut StoryData, credits: u64, change: impl FnOnce(&mut GenerateView, &Pictures)) -> StoryOutput {
    panel(ui, data, mira(Balance::Known(credits)).map(Account::SignedIn), draft(), change)
}

#[story(GeneratePanel, covers = [], drive = Drive::Never)]
fn generate_ready(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, 512, |_, _| ())
}

/// Nothing typed or made yet, before the first permission to send.
#[story(GeneratePanel, covers = [], drive = Drive::Never)]
fn generate_empty(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let draft = Draft { description: String::new(), ..draft() };
    panel(ui, data, mira(Balance::Known(512)).map(Account::SignedIn), draft, |view, _| {
        view.recent.clear();
        view.first_time = true;
    })
}

#[story(GeneratePanel, covers = [], drive = Drive::Never)]
fn generate_loading(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    panel(ui, data, mira(Balance::Loading).map(Account::SignedIn), Draft::default(), |view, _| {
        (view.models, view.price) = (Models::Loading, Price::None);
        view.recent.clear();
    })
}

#[story(GeneratePanel, covers = [], drive = Drive::Never)]
fn generate_models_failed(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, 512, |view, _| (view.models, view.price) = (Models::Failed, Price::None))
}

#[story(GeneratePanel, covers = [], drive = Drive::Never)]
fn generate_model_gone(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let draft = Draft { model: Some(ModelKey::new("gone")), ..draft() };
    panel(ui, data, mira(Balance::Known(512)).map(Account::SignedIn), draft, |view, _| view.price = Price::None)
}

#[story(GeneratePanel, covers = [], drive = Drive::Never)]
fn generate_too_long(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let draft = Draft { description: "A red fox asleep in tall grass. ".repeat(67), ..draft() };
    panel(ui, data, mira(Balance::Known(512)).map(Account::SignedIn), draft, |_, _| ())
}

#[story(GeneratePanel, covers = [], drive = Drive::Never)]
fn generate_price_checking(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, 512, |view, _| view.price = Price::Checking)
}

#[story(GeneratePanel, covers = [], drive = Drive::Never)]
fn generate_price_unavailable(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, 512, |view, _| view.price = Price::Unavailable)
}

#[story(GeneratePanel, covers = [], drive = Drive::Never)]
fn generate_price_changed(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, 512, |view, _| view.price = Price::Changed { was: 5, now: 7 })
}

#[story(GeneratePanel, covers = [], drive = Drive::Never)]
fn generate_not_enough(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, 3, |view, _| view.credit = Some(CreditNews::NotEnough { price: 5, balance: 3, smaller_exists: true }))
}

#[story(GeneratePanel, covers = [], drive = Drive::Never)]
fn generate_credits_low(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, 12, |view, _| view.credit = Some(CreditNews::Low { balance: 12, pictures: 2 }))
}

#[story(GeneratePanel, covers = [], drive = Drive::Never)]
fn generate_sending(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, 512, |view, _| view.work = Work::Sending)
}

#[story(GeneratePanel, covers = [], drive = Drive::Never)]
fn generate_making(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, 507, |view, _| view.work = Work::making(PictureId::new("new"), Some(40), 5))
}

#[story(GeneratePanel, covers = [], drive = Drive::Never)]
fn generate_finished(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, 507, |view, pictures| {
        view.work = Work::finished(PictureId::new("5"), Some(pictures.0[0].clone()), PrivateState::Private, true);
        view.credit = Some(CreditNews::Used { pictures: 1, credits: 5, left: Some(507), low: None });
    })
}

/// A wide picture that could not be made private, with few credits left.
#[story(GeneratePanel, covers = [], drive = Drive::Never)]
fn generate_finished_not_private(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, 12, |view, pictures| {
        view.work = Work::finished(PictureId::new("5"), Some(pictures.0[3].clone()), PrivateState::Failed, true);
        view.credit = Some(CreditNews::Used { pictures: 1, credits: 5, left: Some(12), low: Some(2) });
    })
}

#[story(GeneratePanel, covers = [], drive = Drive::Never)]
fn generate_not_saved(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, 507, |view, _| view.work = Work::not_saved(PictureId::new("5"), NotSaved::Disk))
}

#[story(GeneratePanel, covers = [], drive = Drive::Never)]
fn generate_failed(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, 507, |view, _| view.work = Work::failed(FailedBecause::Other, Some(5)))
}

#[story(GeneratePanel, covers = [], drive = Drive::Never)]
fn generate_unsure(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, 507, |view, _| {
        let mut question = Question::new(PictureId::new("5"), 512);
        question.balance_now = Some(507);
        question.candidates =
            vec![QuestionRow::new("a", "Sample Model", at(day(14), 10, 42)), QuestionRow::new("b", "Sample Model", at(day(14), 10, 44))];
        view.work = Work::Unsure(question);
    })
}

#[story(GeneratePanel, covers = [], drive = Drive::Never)]
fn generate_offline(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    panel(ui, data, mira(last_known()).map(Account::SignedIn), draft(), |view, _| view.reach = Reach::Offline)
}

#[story(GeneratePanel, covers = [], drive = Drive::Never)]
fn generate_record_not_saved(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, 512, |view, _| view.trouble = Some(RecordTrouble::DiskFull))
}

/// Every state a recent picture can have.
#[story(GeneratePanel, covers = [], drive = Drive::Never)]
fn generate_recent_states(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, 512, |view, pictures| {
        let states = [
            ("A balloon over the sea", RecentState::making(Some(40))),
            ("A clock without hands", RecentState::Failed),
            ("A garden in the rain", RecentState::Unsure),
            ("A paper boat", RecentState::NotDownloaded),
            ("A stone bridge", RecentState::NotSaved),
            ("A lost umbrella", RecentState::FileMissing),
        ];
        let rows = states.into_iter().map(|(text, state)| RecentPicture::new(PictureId::new(text), text, "Sample Model", at(day(14), 10, 42), state));
        view.recent.truncate(1);
        view.recent.extend(rows);
        for picture in &mut view.recent[..1] {
            *picture = picture.clone().picture(pictures.0[1].clone()).private(PrivateState::Failed);
        }
        view.unreadable = 1;
    })
}

#[story(GeneratePanel, covers = [], drive = Drive::Never)]
fn generate_signed_out(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    panel(ui, data, Some(Account::SignedOut(SignedOut::ByChoice)), draft(), |_, _| ())
}

#[story(GeneratePanel, covers = [], drive = Drive::Never)]
fn generate_sign_in_ended(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    panel(ui, data, Some(Account::SignedOut(SignedOut::Ended)), draft(), |view, _| view.left_visible = true)
}

#[story(GeneratePanel, covers = [], drive = Drive::Never)]
fn generate_storage_locked(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    panel(ui, data, AccountName::new("mira").map(Account::Locked), draft(), |_, _| ())
}

#[story(GeneratePanel, covers = [], drive = Drive::Never)]
fn generate_long_name(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    panel(ui, data, long_name().map(|name| Account::SignedIn(SignedIn::new(name, Balance::Known(1_234_567)))), draft(), |view, _| {
        let long = "A paper boat on a very long river between two very high mountains in the last light of the day";
        view.recent.insert(
            0,
            RecentPicture::new(PictureId::new("0"), long, "A Sample Model With a Long Name", at(day(14), 11, 5), RecentState::NotDownloaded),
        );
    })
}

#[story(GeneratePanel, covers = [], drive = Drive::Never)]
fn generate_long_translation(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    in_long_words(ui, |ui| with(ui, data, 512, |_, _| ()))
}

#[story(GeneratePanel, covers = [], drive = Drive::Never)]
fn generate_price_unavailable_long_translation(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    in_long_words(ui, |ui| with(ui, data, 512, |view, _| view.price = Price::Unavailable))
}

#[story(GeneratePanel, covers = [], drive = Drive::Never)]
fn generate_making_long_translation(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    in_long_words(ui, |ui| with(ui, data, 507, |view, _| view.work = Work::making(PictureId::new("new"), Some(40), 5)))
}

#[story(GeneratePanel, covers = [], drive = Drive::Never)]
fn generate_not_enough_long_translation(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    in_long_words(ui, |ui| {
        with(ui, data, 3, |view, _| {
            view.credit = Some(CreditNews::NotEnough { price: 5, balance: 3, smaller_exists: true });
        })
    })
}

#[story(GeneratePanel, covers = [], drive = Drive::Never)]
fn generate_failed_long_translation(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    in_long_words(ui, |ui| with(ui, data, 507, |view, _| view.work = Work::failed(FailedBecause::Other, Some(5))))
}

#[story(GeneratePanel, covers = [], drive = Drive::Never)]
fn generate_signed_out_long_translation(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    in_long_words(ui, |ui| panel(ui, data, Some(Account::SignedOut(SignedOut::ByChoice)), draft(), |_, _| ()))
}

#[story(SendDialog, covers = [], drive = Drive::Never)]
fn send(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    hosted(ui, data, (), || SendDialog::new(APP, 5))
}

#[story(SendDialog, covers = [], drive = Drive::Never)]
fn send_long_translation(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    in_long_words(ui, |ui| hosted(ui, data, (), || SendDialog::new(APP, 5)))
}

#[story(StopWaitingDialog, covers = [], drive = Drive::Never)]
fn stop_waiting(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    hosted(ui, data, (), StopWaitingDialog::new)
}

#[story(NewTryDialog, covers = [], drive = Drive::Never)]
fn new_try(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    hosted(ui, data, (), NewTryDialog::new)
}

#[story(QuitDialog, covers = [], drive = Drive::Never)]
fn quit(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    hosted(ui, data, (), || QuitDialog::new(APP, true, 2))
}

fn permission(ui: &mut Ui, shown: PermissionShown) -> StoryOutput {
    StoryOutput { clicked: PermissionRow::new(shown, day(14)).show(ui), ..StoryOutput::default() }
}

#[story(PermissionRow, covers = [], drive = Drive::Never)]
fn permission_until(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    permission(ui, PermissionShown::Until(at(day(14), 11, 42)))
}

#[story(PermissionRow, covers = [], drive = Drive::Never)]
fn permission_not_given(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    permission(ui, PermissionShown::NotGiven)
}
