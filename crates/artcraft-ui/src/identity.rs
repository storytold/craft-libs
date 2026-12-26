//! "Is this you?": the account the browser approved, shown before the sign-in is kept.

use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft_ui::dialog::{Dialog, DialogId, DialogResult, DialogStack, StackDialog, dialog_id};
use craft_ui::display::Text;
use craft_ui::primitives::HAlign;
use craft_ui::runtime::access::{Politeness, announce};
use craft_ui::runtime::env::Env;
use craft_ui::runtime::focus::Initial;
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::style::TypeRole;
use craft_ui::text::DetailText;
use egui::Ui;

use crate::account::{AccountName, in_own_direction};
use crate::look::{body, centered_plate};
use crate::words::ArtCraftWords;
use crate::{ARMED_AFTER, by_person};

/// The most characters of a name that stands on one line of the dialog in the display type; a longer one takes the
/// heading type.
const LARGE_NAME: usize = 16;

/// Is this you?, opened in the app's [`DialogHost`](craft_ui::dialog::DialogHost) when the approval arrives and before
/// anything is saved, so that nobody works in a stranger's account without noticing.
///
/// - Continue finishes with [`DialogResult::Ok`]. Not Me, Escape and the close button finish with
///   [`DialogResult::Cancel`]: the app ends the session.
/// - The account has the focus. No button is the default, so a key press meant for another window accepts nothing.
///   Continue takes no press until the dialog has stood in the focused window for half a second.
/// - An automation client's injected press of Continue is dropped, and automation cannot confirm the dialog.
#[derive(craft_ui::contract::Pattern)]
#[pattern(dialog)]
pub struct IdentityDialog {
    name: AccountName,
    announced: bool,
    open: bool,
}

impl IdentityDialog {
    /// Asks whether the person is `name`.
    pub const fn new(name: AccountName) -> Self {
        IdentityDialog { name, announced: false, open: true }
    }
}

impl StackDialog for IdentityDialog {
    type Result = ();

    fn id(&self) -> DialogId {
        dialog_id("artcraft-identity")
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<()>> {
        let ctx = ui.ctx().clone();
        let words = Env::of(ui).words::<ArtCraftWords>();
        let approved = words.approved_as.fill(&[("name", self.name.as_str())]);
        if !std::mem::replace(&mut self.announced, true) {
            announce(&ctx, approved.clone(), Politeness::Polite);
        }
        let name = &self.name;
        let role = if name.as_str().chars().count() > LARGE_NAME { TypeRole::Heading } else { TypeRole::Display };
        // Continue is no `Accept` button: that role takes Enter and the accent. `Alternative` stands beside Not Me.
        let buttons = [
            FooterButton::new(words.not_me.clone(), DialogRole::Cancel).key("notMe"),
            FooterButton::new(words.go_on.clone(), DialogRole::Alternative).stays_open(true).armed_after(ARMED_AFTER).key("continue"),
        ];
        let shown = Dialog::prompt(words.identity_title.clone())
            .automation_key("artcraftIdentity")
            .buttons(buttons)
            .initial_focus(Initial::Default)
            .opened(Bind::bound(&mut self.open))
            .show(ui, |ui, _| {
                body(ui, |ui| {
                    Text::new(words.browser_signed_in.clone()).show(ui);
                    centered_plate(ui, |ui| {
                        let shown = in_own_direction(&Env::of(ui), name.as_str().to_owned());
                        DetailText::new(shown, words.not_you.clone())
                            .spoken(approved.clone())
                            .role(role)
                            .wraps()
                            .align(HAlign::Center)
                            .default_stop()
                            .show(ui);
                    });
                    Text::new(words.not_you.clone()).show(ui);
                });
            })
            .output;
        if shown.closed.is_some() {
            return Some(DialogResult::Cancel);
        }
        (shown.picked == Some(1) && by_person(&ctx)).then_some(DialogResult::Ok(()))
    }
}
