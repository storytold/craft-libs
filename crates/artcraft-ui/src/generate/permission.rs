//! The account page's row about the permission to send descriptions to ArtCraft.

use craft_i18n::{CalendarDate, DateStyle, DateTime};
use craft_ui::buttons::Button;
use craft_ui::contract::{Gap, Props as _, RowAlign, Show as _, ShowContainer as _, clicked};
use craft_ui::display::{Shade, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::runtime::env::Env;
use craft_ui::style::TypeRole;
use egui::Ui;

use crate::by_person;
use crate::words::ArtCraftWords;

/// The permission the person gave in a [`SendDialog`](crate::SendDialog).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PermissionShown {
    /// None: the app asks before it sends.
    NotGiven,
    /// It ends at this time on the person's clock.
    Until(DateTime),
    /// It lasts until the person turns it off.
    UntilTurnedOff,
}

/// The permission to send descriptions to ArtCraft, with Turn Off while there is one. Show it under the
/// [`AccountPage`](crate::AccountPage).
#[must_use = "show the row with `show`"]
#[derive(craft_ui::contract::Pattern)]
pub struct PermissionRow {
    shown: PermissionShown,
    today: CalendarDate,
}

impl PermissionRow {
    /// The row of the permission `shown`, on the day `today` of the person's clock.
    pub const fn new(shown: PermissionShown, today: CalendarDate) -> Self {
        PermissionRow { shown, today }
    }

    /// Shows the row and reports whether the person pressed Turn Off. A press an automation client injected is not
    /// reported.
    pub fn show(self, ui: &mut Ui) -> bool {
        let env = Env::of(ui);
        let words = env.words::<ArtCraftWords>();
        let lasts = match self.shown {
            PermissionShown::NotGiven => words.permission_none.clone(),
            PermissionShown::UntilTurnedOff => words.permission_always.clone(),
            PermissionShown::Until(at) => {
                let style = if at.date == self.today { DateStyle::TIME } else { DateStyle::DATE_TIME };
                words.permission_until.fill(&[("when", &env.dates().format(at, style))]).into()
            }
        };
        let mut off = false;
        Row::new().fill_width().wrap(true).align(RowAlign::SpaceBetween).id_salt("artcraft permission").show(ui, |ui, _| {
            Stack::new().gap(Gap::Tight).id_salt("texts").show(ui, |ui, _| {
                Text::new(words.permission.clone()).show(ui);
                Text::new(lasts.clone()).role(TypeRole::Label).shade(Shade::Muted).show(ui);
            });
            if self.shown != PermissionShown::NotGiven {
                off |= clicked(&Button::new(words.turn_off.clone()).description(words.permission.as_str()).id_salt("off").show(ui));
            }
        });
        off && by_person(ui.ctx())
    }
}
