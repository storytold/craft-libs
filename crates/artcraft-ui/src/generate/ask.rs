//! The panel's footer: what the next picture costs, and Generate or why it cannot be pressed.

use std::cell::Cell;

use craft_behavior::{IconId, Proposal};
use craft_theme::variant::Variant;
use craft_ui::buttons::{Button, ControlPlace, IconButton, IconButtonShape};
use craft_ui::contract::{Gap, LeastHeight, Props as _, RowAlign, Show as _, ShowContainer as _, Sizing, TooltipSpec, clicked};
use craft_ui::display::{Spinner, SpinnerSize, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::runtime::env::{Env, Label, with_env};
use egui::{Id, Ui};

use super::view::{CreditNews, Draft, GenerateAction, GenerateView, ModelChoice, Models, Price, Reach, RecordTrouble, Work};
use crate::account::{Account, Balance, credits_text};
use crate::look::{centered_text, whole_button};
use crate::words::ArtCraftWords;

/// The line above Generate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Line {
    /// Nothing to say yet: the line keeps its place.
    Empty,
    /// What the picture costs.
    Price(String),
    /// Why no picture can be made.
    Why(String),
    /// The app asks for the price.
    Checking,
    /// There is no price; Try Again stands beside the text.
    Unavailable,
}

/// What the footer shows for the settings of the draft.
#[derive(Clone, Debug)]
pub(crate) struct Ask {
    line: Line,
    /// The credits on the button, when the price is known.
    credits: Option<u64>,
    /// Why Generate cannot be pressed.
    why_not: Option<String>,
    /// The app checks and sends the request.
    sending: bool,
    /// Who can see a new picture, for a person who has not allowed sending yet.
    first_time: Option<String>,
    /// Generate, once the footer was shown.
    pub(crate) button: Cell<Option<Id>>,
}

/// The model the person chose, when the list has it.
pub(crate) fn chosen<'v>(view: &'v GenerateView, draft: &Draft) -> Option<&'v ModelChoice> {
    let Models::Ready(models) = &view.models else { return None };
    models.iter().find(|model| Some(&model.key) == draft.model.as_ref())
}

/// How many characters the description is too long for the chosen model.
pub(crate) fn too_long(view: &GenerateView, draft: &Draft) -> Option<u64> {
    let limit = chosen(view, draft)?.description_limit;
    let over = draft.description.chars().count().saturating_sub(limit);
    (over > 0).then_some(over as u64)
}

/// The credits missing for one picture.
fn missing(account: &Account, view: &GenerateView) -> Option<u64> {
    let known = match (view.price.credits(), account.signed_in().map(|signed_in| signed_in.balance)) {
        (Some(price), Some(Balance::Known(balance))) => Some((price, balance)),
        _ => None,
    };
    let told = match view.credit {
        // While there is no price for the settings, the news is about earlier ones.
        Some(CreditNews::NotEnough { price, balance, .. }) if view.price.credits().is_some() => Some((price, balance)),
        _ => None,
    };
    let (price, balance) = known.or(told)?;
    (price > balance).then(|| price - balance)
}

impl Ask {
    pub(crate) fn new(env: &Env, words: &ArtCraftWords, app: &str, account: &Account, view: &GenerateView, draft: &Draft) -> Self {
        let number = |n: u64| env.format().integer(n);
        let missing = missing(account, view).map(|more| words.need_more.text(more, &number(more)));
        let blocked = Self::blocked(words, app, account, view);
        let line = match (&blocked, &missing) {
            (Some((why, true)), _) => Line::Why(why.clone()),
            (Some((_, false)), _) => Line::Empty,
            (None, Some(more)) => Line::Why(more.clone()),
            (None, None) => price_line(env, words, account, view.price),
        };
        let why_not = blocked.map(|(why, _)| why).or(missing).or_else(|| Self::unfinished(env, words, view, draft));
        let first_time = view.first_time && account.signed_in().is_some() && !view.work.is_running();
        Ask {
            line,
            credits: view.price.credits(),
            why_not,
            sending: matches!(view.work, Work::Sending),
            first_time: first_time.then(|| words.first_time.fill(&[("app", app)])),
            button: Cell::new(None),
        }
    }

    /// What a screen reader is told about the price, when the line is about it.
    pub(crate) fn price_said(&self, words: &ArtCraftWords) -> Option<String> {
        match &self.line {
            Line::Price(text) => Some(text.clone()),
            Line::Unavailable => Some(words.price_unavailable.as_str().to_owned()),
            Line::Empty | Line::Why(_) | Line::Checking => None,
        }
    }

    /// Why no picture can be made now, whatever the settings, and whether the line above the button says it: a card
    /// above the form says the others.
    fn blocked(words: &ArtCraftWords, app: &str, account: &Account, view: &GenerateView) -> Option<(String, bool)> {
        if account.signed_in().is_none() {
            return Some((words.locked.fill(&[("app", app)]), false));
        }
        if view.work.is_running() {
            return Some((words.one_at_a_time.as_str().to_owned(), true));
        }
        if matches!(view.work, Work::Unsure(_)) {
            return Some((words.answer_first.as_str().to_owned(), true));
        }
        match view.reach {
            Reach::Online => {}
            Reach::Offline => return Some((words.offline_short.as_str().to_owned(), true)),
            Reach::NotResponding => return Some((words.service_silent_short.as_str().to_owned(), true)),
        }
        (view.trouble == Some(RecordTrouble::NoFolder)).then(|| (words.no_records.fill(&[("app", app)]), false))
    }

    /// What the draft still needs, or what the app is still asking for.
    fn unfinished(env: &Env, words: &ArtCraftWords, view: &GenerateView, draft: &Draft) -> Option<String> {
        let plain = |label: &craft_ui::runtime::env::Label| Some(label.as_str().to_owned());
        match view.models {
            Models::Loading => return plain(&words.models_loading),
            Models::Failed => return plain(&words.models_failed),
            Models::Ready(_) => {}
        }
        let Some(model) = chosen(view, draft) else {
            return plain(if draft.model.is_some() { &words.model_gone } else { &words.choose_first });
        };
        // A model with no shapes or no sizes leaves nothing to choose there.
        // One that the list cannot name is not chosen either: the person would not see what they pay for.
        let shape = draft.shape.as_ref().filter(|shape| model.shapes.contains(shape) && shape.name(words).is_some());
        let size = draft.size.as_ref().filter(|size| model.sizes.contains(size) && size.name().is_some());
        let (shape, size) = (model.shapes.is_empty() || shape.is_some(), model.sizes.is_empty() || size.is_some());
        if !(shape && size) {
            return plain(&words.choose_first);
        }
        if draft.description.trim().is_empty() {
            return plain(&words.describe_first);
        }
        if let Some(over) = too_long(view, draft) {
            return Some(words.too_long.text(over, &env.format().integer(over)));
        }
        match view.price {
            Price::Known(_) | Price::Changed { .. } => None,
            Price::None | Price::Checking => plain(&words.price_checking),
            Price::Unavailable => plain(&words.price_unavailable),
        }
    }

    /// Shows the footer. With `quiet` another button is the panel's main one.
    pub(crate) fn show(&self, ui: &mut Ui, words: &ArtCraftWords, quiet: bool) -> Option<GenerateAction> {
        let env = Env::of(ui);
        let mut action = None;
        Stack::new().fill_width().gap(Gap::Stack).id_salt("ask").show(ui, |ui, _| {
            if let Some(first_time) = &self.first_time {
                centered_text(ui, first_time.clone());
            }
            // The line has the height of the highest one, so the button stays in place while the price comes and goes and
            // while a picture is made.
            let width = ui.available_width();
            let retry = Button::new(words.try_again.clone()).with_changes(ui).measure_in(ui, Proposal::Ideal);
            let gap = env.tokens.space.gap.inline;
            let tall = |ui: &mut Ui, text: &Label, width: f32| {
                let column = Stack::new().fill_width();
                column.with_changes(ui).measure_in(ui, Proposal::Width(width), |ui, _| _ = Text::new(text.clone()).show(ui)).y
            };
            let busy = tall(ui, &words.one_at_a_time, width);
            let beside = tall(ui, &words.price_unavailable, width - retry.x - gap);
            // Long words beside a long button would take many lines, so an icon stands for the button then.
            let short = beside > LINES * Text::new("0").with_changes(ui).measure_in(ui, Proposal::Ideal).y + 0.5;
            let unavailable = if short { tall(ui, &words.price_unavailable, width - retry.y - gap) } else { beside };
            let height = retry.y.max(busy).max(unavailable);
            action = action.take().or(price_row(ui, words, &self.line, height, short));
            action = action.take().or(self.button(ui, &env, words, quiet));
        });
        action
    }

    fn button(&self, ui: &mut Ui, env: &Env, words: &ArtCraftWords, quiet: bool) -> Option<GenerateAction> {
        let label = match self.credits {
            Some(credits) => words.generate_for.fill(&[("credits", &credits_text(env, words, credits))]).into(),
            None => words.generate.clone(),
        };
        // A button that is sending keeps the focus and takes no press.
        let mut button =
            Button::new(label).sizing(Sizing::FillWidth).id_salt("generate").loading(self.sending).enabled(self.sending || self.why_not.is_none());
        if !quiet {
            button = button.variant(Variant::PRIMARY);
        }
        if let Some(why) = &self.why_not {
            button = button.description(why.clone()).tooltip(TooltipSpec::new(why.clone()).disabled_text(why.clone()));
        }
        let place = |overrides: &mut craft_ui::runtime::env::Overrides| {
            overrides.values.set(ControlPlace::CallToAction);
        };
        let shown = with_env(ui, place, |ui| button.show(ui));
        self.button.set(Some(shown.id));
        let pressed = clicked(&shown);
        let credits = self.offered().filter(|_| pressed)?;
        Some(GenerateAction::Generate { credits })
    }

    /// The price of a picture, when Generate can be pressed.
    pub(crate) fn offered(&self) -> Option<u64> {
        self.credits.filter(|_| self.why_not.is_none())
    }
}

/// What the line above Generate says about `price`.
fn price_line(env: &Env, words: &ArtCraftWords, account: &Account, price: Price) -> Line {
    let credits = |n: u64| credits_text(env, words, n);
    let number = |n: u64| env.format().integer(n);
    match price {
        Price::None => Line::Empty,
        Price::Checking => Line::Checking,
        Price::Unavailable => Line::Unavailable,
        Price::Changed { was, now } => Line::Price(words.price_changed.fill(&[("was", &number(was)), ("credits", &credits(now))])),
        Price::Known(price) => {
            let balance = account.signed_in().map(|signed_in| signed_in.balance);
            Line::Price(match balance {
                Some(Balance::Known(balance)) => {
                    words.price_left.fill(&[("credits", &credits(price)), ("left", &number(balance.saturating_sub(price)))])
                }
                _ => words.price_alone.fill(&[("credits", &credits(price))]),
            })
        }
    }
}

/// The most lines that stand beside a whole Try Again.
const LINES: f32 = 3.0;

/// Shows `line` in the middle of a row at least `height` high. With `short` Try Again is an icon.
fn price_row(ui: &mut Ui, words: &ArtCraftWords, line: &Line, height: f32, short: bool) -> Option<GenerateAction> {
    let mut retry = false;
    let row = Row::new().fill_width().least_height(LeastHeight::Points(height)).center_line().id_salt("price");
    match line {
        Line::Empty => _ = row.show(ui, |_, _| ()),
        Line::Checking => {
            row.align(RowAlign::Center).show(ui, |ui, _| {
                Spinner::new().extent(SpinnerSize::Sm).show(ui);
                Text::new(words.price_checking.clone()).show(ui);
            });
        }
        Line::Unavailable => {
            row.align(RowAlign::SpaceBetween).show(ui, |ui, _| {
                // The text wraps in the room the button leaves.
                Stack::new().fill_width().id_salt("text").show(ui, |ui, _| {
                    Text::new(words.price_unavailable.clone()).show(ui);
                });
                retry |= if short {
                    let again = IconButton::new(IconId::new("refresh")).label(words.try_again.clone()).tooltip(words.try_again.clone());
                    clicked(&again.shape(IconButtonShape::Square).id_salt("retry").show(ui))
                } else {
                    whole_button(ui, "retry", || Button::new(words.try_again.clone()))
                };
            });
        }
        // The price is in the ink of a value.
        Line::Price(text) => {
            let high = |text: &str| Text::new(text.to_owned()).with_changes(ui).measure_in(ui, Proposal::Ideal).y;
            let wraps = high(text) > high("0") + 0.5;
            row.align(RowAlign::Center).show(ui, |ui, _| if wraps { centered_text(ui, text.clone()) } else { _ = Text::new(text.clone()).show(ui) });
        }
        Line::Why(text) => {
            row.align(RowAlign::Center).show(ui, |ui, _| centered_text(ui, text.clone()));
        }
    }
    retry.then_some(GenerateAction::RetryPrice)
}
