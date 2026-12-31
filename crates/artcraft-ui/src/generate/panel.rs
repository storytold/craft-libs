//! The Generate Image panel.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use craft_behavior::{IconId, Proposal};
use craft_keymap::Key;
use craft_theme::variant::Tone;
use craft_ui::contract::{Gap, Props as _, RowAlign, Show as _, ShowContainer as _, response_of};
use craft_ui::display::{Divider, Shade};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::notices::{EmptyStateLook, Notice, NoticeAction, NoticeIcon, NoticeLayout};
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::access::{Politeness, announce};
use craft_ui::runtime::env::{Env, Label, Overrides, with_env};
use craft_ui::runtime::focus::{FocusRequest, focus_in_run, has_any};
use craft_ui::runtime::frame::{clock, request_repaint};
use craft_ui::runtime::keys::{escape_places, held};
use craft_ui::runtime::measure;
use craft_ui::runtime::overlay::{covered_by_modal, open_popups};
use craft_ui::runtime::pointer::press_state;
use craft_ui::sections::{FooterEdge, Panel};
use craft_ui::style::TypeRole;
use egui::{Context, Id, Ui, ViewportId};

use super::ask::Ask;
use super::form::form;
use super::recent::recent;
use super::view::{CreditNewsKind, Draft, GenerateAction, GenerateView, Models, PictureId, Price, Reach, RecordTrouble, Work};
use super::work;
use crate::account::{Account, AccountAction, SignedIn, WebPage, one_ending, text_in_own_direction};
use crate::look::{centered_text, end_gap, warning};
use crate::notices::{AccountNotices, FocusIn, Kind, News, NoticePress, Step};
use crate::page::{browser_link, page_link};
use crate::row::balance_row;
use crate::words::ArtCraftWords;
use crate::{by_person, takes_press};

/// Where a price that the person asked for stands.
#[derive(Clone, Copy, Debug, Default)]
enum PriceAsked {
    #[default]
    No,
    /// The person changed a setting or pressed Try Again while the panel showed this price.
    At(Price),
    /// The app is asking.
    Checking,
}

/// The price on a Generate that can be pressed, and since when the person sees it.
#[derive(Clone, Copy, Debug, Default)]
struct Offer {
    /// The price; `None` while the button cannot be pressed.
    credits: Option<u64>,
    /// How many things can stand over the button or in its place.
    covers: usize,
    /// The last frame of the window that showed the panel.
    frame: u64,
    /// When the wait began. It begins in the frame after the one that first shows the price, because a slow frame shows
    /// nothing until it ends, and not before the person lets go of the pointer, Enter and Space.
    since: Option<f64>,
    /// The person held the pointer, Enter or Space at the end of the last pass.
    held: bool,
    /// The press of the running pass began before the wait was over, so it does not count.
    early: bool,
    /// Generate, when the last run of the panel showed it.
    button: Option<Id>,
}

/// Whether the person presses the pointer, Enter or Space in the running pass, and whether they still hold it. Other keys
/// do not press a button, and a browser can leave out the release of a shortcut's letter.
fn pressing(ctx: &Context) -> (bool, bool) {
    let key = held(ctx).iter().any(|key| matches!(key, Key::Enter | Key::Space));
    // A tracked read: a release outside the panel runs a panel that a dock only repeats.
    let pointer = press_state(ctx);
    let down = !pointer.buttons.is_empty();
    (key || down || pointer.press.is_some() || pointer.release.is_some(), key || down)
}

impl Offer {
    /// Follows the price that can be pressed in the running pass.
    fn follow(&mut self, ui: &Ui, credits: Option<u64>, covers: usize) {
        let ctx = ui.ctx();
        let frame = ctx.cumulative_frame_nr();
        let last = std::mem::replace(&mut self.frame, frame);
        let (pressing, held) = pressing(ctx);
        // The window can go on without the panel, as with another dock tab in front. A dock that repeats what a settled
        // panel drew shows the button without a run of the panel, so the frames do not tell.
        let in_view = self.button.is_some_and(|button| response_of(ui, button).is_some());
        if !in_view || (self.credits, self.covers) != (credits, covers) {
            (self.credits, self.covers, self.since) = (credits, covers, None);
        } else if self.since.is_none() && frame != last && !held {
            self.since = Some(clock(ctx));
        }
        // A press after a release is a new one, even in the very next frame.
        let goes_on = std::mem::replace(&mut self.held, held);
        self.early = pressing && if goes_on { self.early } else { !self.waited(ctx) };
    }

    /// Notes the button that the running pass showed. The wait begins in the next frame.
    fn shown(&mut self, ctx: &Context, button: Option<Id>) {
        self.button = button;
        if button.is_some() && self.since.is_none() && !self.held {
            request_repaint(ctx);
        }
    }

    /// Whether the wait is over.
    fn waited(&self, ctx: &Context) -> bool {
        self.since.is_some() && takes_press(ctx, self.since)
    }

    /// Whether the press of the running pass counts. The next one has to wait again.
    fn take(&mut self, ctx: &Context) -> bool {
        let taken = self.waited(ctx) && !self.early;
        if taken {
            self.since = None;
            request_repaint(ctx);
        }
        taken
    }
}

/// What the panel remembers between passes. It is kept with the account's notices, so that every window of the app says a
/// thing once.
#[derive(Clone, Debug, Default)]
pub(crate) struct PanelMemory {
    asked: PriceAsked,
    /// The price that changed at the press, once it was announced.
    changed: Option<(u64, u64)>,
    /// What each panel offers, by its window and itself: a dialog can cover one of them.
    offers: HashMap<(ViewportId, Id), Offer>,
    /// What was announced about the picture under way, and which one it was about, while it stands.
    told: Option<(Option<PictureId>, String)>,
    /// What was announced about the records.
    trouble: Option<RecordTrouble>,
    /// The person went back to the form while a picture is being made.
    in_background: bool,
    /// The finished picture that has the panel's main button.
    fresh: Option<PictureId>,
    /// The finished picture after which the person went on with the form.
    done_with: Option<PictureId>,
    /// The panel whose description takes the focus once the form shows: the person went back to it.
    to_description: Option<Id>,
    /// The panel in which Try Again of a failure takes the focus, and the description otherwise: the button that had it is
    /// gone.
    refocus: Option<Id>,
    /// The panel in which a button was pressed with the keyboard, and the last pass of its window in which one of its
    /// controls had the focus.
    after_press: Option<(Id, u64)>,
    /// The question the app is looking for a picture for.
    looking: Option<PictureId>,
    /// The question for which a search has ended, well or not.
    tried: Option<PictureId>,
    /// The person asked for the models again, and whether the app has begun to read them.
    models_asked: Option<bool>,
}

/// How many passes later a lost focus still counts as lost from the panel: the focus leaves a closing dialog in a pass or
/// two.
const SOON: u64 = 3;

impl PanelMemory {
    /// What a search in the account and a new reading of the models came to.
    fn answers(&mut self, words: &ArtCraftWords, view: &GenerateView) -> Vec<String> {
        let mut say = Vec::new();
        match &view.work {
            Work::Unsure(question) if question.looking => self.looking = Some(question.id.clone()),
            Work::Unsure(question) => {
                if self.looking.take().is_some_and(|looking| looking == question.id) {
                    self.tried = Some(question.id.clone());
                    say.push(work::found(words, question).as_str().to_owned());
                }
            }
            _ => (self.looking, self.tried) = (None, None),
        }
        match (self.models_asked, &view.models) {
            (Some(_), Models::Loading) => self.models_asked = Some(true),
            (Some(true), Models::Failed) => {
                self.models_asked = None;
                say.push(words.models_failed.as_str().to_owned());
            }
            (_, Models::Ready(_)) => self.models_asked = None,
            _ => {}
        }
        say
    }

    /// Follows the focus after a press with the keyboard: when the pressed button goes, another control takes the focus.
    /// `held` is the focus in the panel, with whether its ring shows. Focus the person moved elsewhere stays there.
    fn follow_focus(&mut self, ui: &Ui, owner: Id, pressed: bool, held: Option<bool>) {
        let ctx = ui.ctx();
        let pass = ctx.cumulative_pass_nr();
        if pressed && held == Some(true) {
            self.after_press = Some((owner, pass));
            return;
        }
        let Some((_, last)) = self.after_press.filter(|(panel, _)| *panel == owner) else { return };
        if held.is_some() || covered_by_modal(ctx) {
            self.after_press = Some((owner, pass));
            return;
        }
        let moved = ui.input(|input| input.pointer.any_down() || input.pointer.any_released()) || !escape_places(ctx).is_empty();
        if moved || pass.saturating_sub(last) > SOON {
            self.after_press = None;
        } else if !has_any(ctx) {
            self.after_press = None;
            self.refocus = Some(owner);
            request_repaint(ctx);
        } else {
            // A button that is gone holds the focus until the pass ends.
            request_repaint(ctx);
        }
    }

    /// Follows `view` and gives what there is to announce.
    fn follow(&mut self, env: &Env, words: &ArtCraftWords, app: &str, view: &GenerateView, ask: &Ask) -> Vec<String> {
        let mut say = self.answers(words, view);
        if !view.work.is_running() {
            self.in_background = false;
        }
        self.fresh = match &view.work {
            Work::Finished { id, .. } if self.done_with.as_ref() != Some(id) => Some(id.clone()),
            _ => None,
        };
        let news = work::news(env, words, app, &view.work).map(|text| (work::picture_of(&view.work).cloned(), text));
        if news != self.told {
            say.extend(news.as_ref().map(|(_, text)| text.clone()));
            self.told = news;
        }
        if view.work.is_running() {
            // The records are tried again: the same trouble after that is news.
            self.trouble = None;
        } else if view.trouble != self.trouble {
            self.trouble = view.trouble;
            say.extend(view.trouble.map(|trouble| trouble_text(words, app, trouble)));
        }
        if matches!(view.price, Price::Checking) && !matches!(self.asked, PriceAsked::No) {
            self.asked = PriceAsked::Checking;
        }
        let answered = match self.asked {
            PriceAsked::No => false,
            PriceAsked::At(before) => !matches!(view.price, Price::None | Price::Checking) && view.price != before,
            PriceAsked::Checking => !matches!(view.price, Price::Checking),
        };
        let changed = match view.price {
            Price::Changed { was, now } => Some((was, now)),
            _ => None,
        };
        let news = answered || (changed.is_some() && changed != self.changed);
        let price = news.then(|| ask.price_said(words)).flatten();
        if answered {
            self.asked = PriceAsked::No;
        }
        // While the line above Generate is about something else, the changed price is still to be said.
        if changed.is_none() || price.is_some() {
            self.changed = changed;
        }
        say.extend(price);
        say
    }

    /// Follows what the person did in the panel `owner`: `edited` is whether the form changed.
    fn pressed(&mut self, owner: Id, view: &GenerateView, action: Option<&GenerateAction>, edited: bool) {
        match action {
            Some(GenerateAction::Changed | GenerateAction::RetryPrice) => self.asked = PriceAsked::At(view.price),
            Some(GenerateAction::ContinueInBackground) => (self.in_background, self.to_description) = (true, Some(owner)),
            Some(GenerateAction::BackToForm | GenerateAction::TryAgain(_)) => self.to_description = Some(owner),
            Some(GenerateAction::RetryModels) => self.models_asked = Some(false),
            _ => {}
        }
        if edited || matches!(action, Some(GenerateAction::Dismissed(CreditNewsKind::Used))) {
            self.done_with = self.fresh.take().or(self.done_with.take());
        }
    }
}

/// Takes the request in `slot` when it is for the panel `owner`.
fn asked_of(slot: &mut Option<Id>, owner: Id) -> bool {
    slot.take_if(|panel| *panel == owner).is_some()
}

fn trouble_text(words: &ArtCraftWords, app: &str, trouble: RecordTrouble) -> String {
    let text = match trouble {
        RecordTrouble::NoFolder => &words.no_records,
        RecordTrouble::DiskFull => &words.record_disk_full,
        RecordTrouble::NotWritable => &words.record_folder,
    };
    text.fill(&[("app", app)])
}

/// The presses of a pass: the first one counts.
#[derive(Default)]
struct Presses(RefCell<Option<GenerateAction>>);

impl Presses {
    fn note(&self, action: Option<GenerateAction>) {
        if let Some(action) = action {
            self.0.borrow_mut().get_or_insert(action);
        }
    }

    fn account(&self, action: Option<AccountAction>) {
        self.note(action.map(GenerateAction::Account));
    }

    fn notice(&self, press: Option<NoticePress>) {
        self.note(press.map(|press| match press {
            NoticePress::Account(action) => GenerateAction::Account(action),
            NoticePress::Reconnect => GenerateAction::RetryConnection,
            NoticePress::Dismissed(kind) => GenerateAction::Dismissed(kind),
        }));
    }
}

/// Generate Image: makes a picture from a description. The panel fills a dock tab, which names it
/// ([`ArtCraftWords::generate_title`]).
///
/// The account stands at the top. Below it scroll the picture under way or just finished, the form and Recent Pictures,
/// and the price and Generate stay in view at the bottom. Signed out, the panel says what an account is for. Every
/// notice about the account and its credits is one of [`AccountNotices`], one at a time.
///
/// - Every press comes back as a [`GenerateAction`], and the panel does nothing else: the app checks the price again,
///   asks for permission with a [`SendDialog`](crate::SendDialog), sends and saves.
/// - Generate has the price in its name. When it cannot be pressed, its tooltip and its description say why, and the
///   price line keeps its height.
/// - Generate takes no press for half a second after a press, after a price came or changed, after it could not be
///   pressed, and after the panel came into view: a double click makes one picture, and a press agrees to the price the
///   person saw.
/// - The panel tells a screen reader once when a picture failed, could not be saved or may have been charged, and it
///   tells the new price after the person changed a setting. The focus does not move when a picture finishes. When a button
///   pressed with the keyboard goes, Try Again of a failure or else the description takes the focus.
/// - After [`GenerateAction::ContinueInBackground`] the panel shows the form while [`GenerateView::work`] stays
///   [`Work::Making`].
/// - A press an automation client injected is reported only for [`GenerateAction::Changed`],
///   [`GenerateAction::ContinueInBackground`], [`GenerateAction::Dismissed`] and [`AccountAction::Refresh`].
#[must_use = "show the panel with `show`"]
#[derive(craft_ui::contract::Pattern)]
pub struct GeneratePanel<'a> {
    app: &'a str,
    account: &'a Account,
    view: &'a GenerateView,
    draft: &'a mut Draft,
    notices: &'a mut AccountNotices,
}

impl<'a> GeneratePanel<'a> {
    /// The panel of `account` in the app named `app`. `draft` is the app's one [`Draft`], and `notices` its one
    /// [`AccountNotices`].
    pub fn new(app: &'a str, account: &'a Account, view: &'a GenerateView, draft: &'a mut Draft, notices: &'a mut AccountNotices) -> Self {
        GeneratePanel { app, account, view, draft, notices }
    }

    /// Shows the panel and reports what the person asked for.
    pub fn show(self, ui: &mut Ui) -> Option<GenerateAction> {
        let GeneratePanel { app, account, view, draft, notices } = self;
        let ctx = ui.ctx().clone();
        let env = Env::of(ui);
        let words = env.words::<ArtCraftWords>();
        let step = notices.settle(ui, app, account, Some(News { credit: view.credit, reach: view.reach, priced: view.price.credits().is_some() }));
        let ask = Ask::new(&env, &words, app, account, view, draft);
        // While the password storage is locked, the panel shows the form and not the failure.
        let failed = account.signed_in().is_some() && matches!(view.work, Work::Failed { .. });
        let panel_key = (ctx.viewport_id(), step.owner);
        if !measure::active(&ctx) {
            // A failure stands in place of the button, and a dialog or a menu can stand over it: the wait begins again when
            // that goes. A popup that stays holds nothing back, because the panel can be in one itself.
            let here = ui.max_rect().intersect(ui.clip_rect());
            let popups = open_popups(&ctx).iter().filter(|(_, _, popup)| popup.intersects(here)).count();
            let covers = usize::from(failed) + usize::from(covered_by_modal(&ctx)) + popups;
            notices.panel.offers.entry(panel_key).or_default().follow(ui, ask.offered(), covers);
        }
        if !measure::active(&ctx) && account.signed_in().is_some() {
            for news in notices.panel.follow(&env, &words, app, view, &ask) {
                announce(&ctx, news, Politeness::Polite);
            }
        }
        let presses = Presses::default();
        let credits_focused = Cell::new(false);
        let before = draft.clone();
        let quiet = notices.panel.fresh.is_some();
        let mut panel = Panel::new(words.generate_title.clone()).id_salt("artcraft generate");
        if let Some(signed_in) = account.signed_in() {
            let (step, presses, focused) = (&step, &presses, &credits_focused);
            panel = panel.strip(move |ui, _| {
                Stack::new().fill_width().gap(Gap::Stack).id_salt("strip").show(ui, |ui, _| {
                    let mut has_focus = false;
                    presses.account(balance_row(ui, signed_in, step, &mut has_focus));
                    focused.set(focused.get() | has_focus);
                    end_gap(ui);
                });
            });
        }
        if account.name().is_none() {
            let placed = if view.can_trace { &words.placed_as_images } else { &words.placed_only };
            panel = panel.footer_edge(FooterEdge::Ruled).footer(|ui, _| centered_text(ui, placed.clone()));
        } else if !failed {
            let (words, presses, ask) = (words.clone(), &presses, &ask);
            panel = panel.footer_edge(FooterEdge::Ruled).footer(move |ui, _| presses.note(ask.show(ui, &words, quiet)));
        }
        let (_, focused) = focus_in_run(&ctx, || {
            panel.show(ui, |ui, _| {
                let mut body = Body { app, account, view, words: &words, step: &step, presses: &presses, draft: &mut *draft, notices: &mut *notices };
                body.show(ui);
            })
        });
        if measure::active(&ctx) {
            return None;
        }
        let mut action = presses.0.into_inner().filter(|action| action.is_harmless() || by_person(&ctx));
        let offer = notices.panel.offers.entry(panel_key).or_default();
        offer.shown(&ctx, ask.button.get());
        if matches!(action, Some(GenerateAction::Generate { .. })) && !offer.take(&ctx) {
            action = None;
        }
        notices.panel.pressed(step.owner, view, action.as_ref(), *draft != before);
        if account.signed_in().is_none() {
            (notices.panel.to_description, notices.panel.refocus) = (None, None);
        } else if matches!(action, Some(GenerateAction::ContinueInBackground | GenerateAction::BackToForm | GenerateAction::TryAgain(_))) {
            request_repaint(&ctx);
        }
        // A Refresh, a changed setting and a closed notice have their own ways with the focus.
        let sends = action.as_ref().is_some_and(|action| !action.is_harmless() && !matches!(action, GenerateAction::Account(_)));
        notices.panel.follow_focus(ui, step.owner, sends && notices.panel.to_description.is_none(), focused);
        let on_account = match action {
            Some(GenerateAction::Account(action)) => Some(action),
            _ => None,
        };
        notices.asked_for(ui, account, on_account, FocusIn { panel: focused.is_some(), credits: credits_focused.get() });
        if action.is_some() {
            return action;
        }
        notices.take_low_shown().then_some(GenerateAction::LowShown)
    }
}

/// The scrolling part of the panel.
struct Body<'b> {
    app: &'b str,
    account: &'b Account,
    view: &'b GenerateView,
    words: &'b ArtCraftWords,
    step: &'b Step,
    presses: &'b Presses,
    draft: &'b mut Draft,
    notices: &'b mut AccountNotices,
}

impl Body<'_> {
    fn show(&mut self, ui: &mut Ui) {
        match self.account {
            Account::SignedOut(_) => self.signed_out(ui),
            Account::Locked(_) => self.locked(ui),
            Account::SignedIn(signed_in) => self.signed_in(ui, signed_in),
        }
    }

    /// The notice of the pass.
    fn notice(&mut self, ui: &mut Ui) {
        let press = self.notices.show(ui, self.app, self.account, self.step, true);
        self.presses.notice(press);
    }

    fn stack(&mut self, ui: &mut Ui, mut content: impl FnMut(&mut Self, &mut Ui)) {
        Stack::new().fill_width().gap(Gap::Section).id_salt("body").show(ui, |ui, _| content(self, ui));
    }

    fn signed_out(&mut self, ui: &mut Ui) {
        self.stack(ui, |body, ui| {
            if body.view.left_visible {
                warning(ui, body.words.left_visible.clone());
            }
            body.notice(ui);
        });
        let (words, presses, take_focus) = (self.words, self.presses, self.step.focus_lost);
        work::in_middle(ui, |ui| invitation(ui, words, presses, take_focus));
    }

    /// The storage's notice over the form, which waits for it.
    fn locked(&mut self, ui: &mut Ui) {
        self.stack(ui, |body, ui| {
            body.notice(ui);
            let disabled = |overrides: &mut Overrides| overrides.enabled = Some(false);
            with_env(ui, disabled, |ui| form(ui, body.words, body.view, body.draft, false));
            end_gap(ui);
        });
    }

    fn signed_in(&mut self, ui: &mut Ui, signed_in: &SignedIn) {
        let (words, view, app) = (self.words, self.view, self.app);
        if let Work::Failed { why, price } = view.work {
            if self.step.kind.is_some() {
                self.stack(ui, Body::notice);
            }
            let take_focus = !measure::active(ui.ctx()) && asked_of(&mut self.notices.panel.refocus, self.step.owner);
            self.presses.note(work::failed(ui, words, (why, price), take_focus));
            return;
        }
        self.stack(ui, |body, ui| {
            let presses = body.presses;
            let hidden = body.notices.panel.in_background;
            let finished = matches!(view.work, Work::Finished { .. });
            let shows_work = finished || (view.work.is_running() && !hidden);
            // The notice of a picture stands with the picture.
            let with_picture = finished && body.step.kind == Some(Kind::Used);
            if !with_picture {
                body.notice(ui);
            }
            if !shows_work && !body.step.sells() && view.reach == Reach::Online {
                presses.account(buy_link(ui, words, signed_in));
                Divider::horizontal().id_salt("buy rule").show(ui);
            }
            let has_block = match &view.work {
                Work::Sending if !hidden => {
                    presses.note(work::making(ui, words, None));
                    true
                }
                Work::Making { percent, price, .. } if !hidden => {
                    presses.note(work::making(ui, words, Some((*percent, *price))));
                    true
                }
                Work::Finished { id, picture, private, trace } => {
                    presses.note(work::finished(ui, words, view, (id, picture.as_ref()), (*private, *trace)));
                    if with_picture {
                        body.notice(ui);
                    }
                    true
                }
                Work::NotSaved { id, why } => {
                    presses.note(work::not_saved(ui, words, app, id, *why));
                    true
                }
                Work::Unsure(question) => {
                    let tried = body.notices.panel.tried.as_ref() == Some(&question.id);
                    presses.note(work::question(ui, words, view, question, tried));
                    true
                }
                Work::Idle | Work::Sending | Work::Making { .. } | Work::Failed { .. } => false,
            };
            if has_block {
                Divider::horizontal().id_salt("work rule").show(ui);
            }
            if let Some(trouble) = view.trouble {
                warning(ui, trouble_text(words, app, trouble));
            }
            let (owner, memory) = (body.step.owner, &mut body.notices.panel);
            let asked = !measure::active(ui.ctx()) && (asked_of(&mut memory.to_description, owner) | asked_of(&mut memory.refocus, owner));
            presses.note(form(ui, words, view, body.draft, asked));
            Divider::horizontal().id_salt("recent rule").show(ui);
            presses.note(recent(ui, words, view));
            end_gap(ui);
        });
    }
}

/// Buy Credits on Website, as a link over the account the website must be signed in to.
fn buy_link(ui: &mut Ui, words: &ArtCraftWords, signed_in: &SignedIn) -> Option<AccountAction> {
    let mut pressed = false;
    Stack::new().gap(Gap::Tight).id_salt("buy").show(ui, |ui, _| {
        pressed |= browser_link(ui, WebPage::BuyCredits, words.buy.clone(), TypeRole::Label, &words.opens_browser);
        let check = one_ending(&words.check_website_short.fill(&[("name", &signed_in.name.short())]));
        text_in_own_direction(&Env::of(ui), check).role(TypeRole::Label).shade(Shade::Muted).show(ui);
    });
    pressed.then_some(AccountAction::Open(WebPage::BuyCredits))
}

/// What the panel is for, in its middle. Sign In takes the focus with `take_focus`.
fn invitation(ui: &mut Ui, words: &ArtCraftWords, presses: &Presses, take_focus: bool) {
    let sparkles = NoticeIcon::Custom(IconSpec::svg(IconId::new("sparkles")));
    let mut notice = Notice::new(Tone::Neutral, words.generate_invite_more.clone())
        .layout(NoticeLayout::Centred)
        .icon(sparkles)
        .title(words.generate_invite.clone())
        .action(NoticeAction::new(words.sign_in.clone()).primary())
        .id_salt("invitation");
    if take_focus {
        notice = notice.request_focus(FocusRequest::Take);
    }
    let feature = |overrides: &mut Overrides| {
        overrides.values.set(EmptyStateLook::Feature);
    };
    if with_env(ui, feature, |ui| notice.show(ui)).action.is_some() {
        presses.account(Some(AccountAction::SignIn));
    }
    // The links stand side by side, or one under the other where they do not fit; both ways in the middle.
    let links = [(&words.create_account, WebPage::CreateAccount), (&words.about_credits, WebPage::AboutCredits)];
    let both = Row::new().gap(Gap::Section);
    let width = both.with_changes(ui).measure_in(ui, Proposal::Ideal, |ui, _| {
        for (label, page) in links {
            page_link(ui, words, label.clone(), page);
        }
    });
    // Links too long for the room are measured as wide as the room.
    let lines: &[&[(&Label, WebPage)]] = if width.x < ui.available_width() - 0.5 { &[&links] } else { &[&links[..1], &links[1..]] };
    for (at, line) in lines.iter().enumerate() {
        Row::new().fill_width().align(RowAlign::Center).gap(Gap::Section).id_salt(("links", at)).show(ui, |ui, _| {
            for (label, page) in *line {
                presses.account(page_link(ui, words, (*label).clone(), *page));
            }
        });
    }
}
