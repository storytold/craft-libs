# craft-artcraft-ui

The ArtCraft account screens and the Generate Image panel the Craft apps share. The screens take plain data and report
the button pressed. The crate makes no network request, opens no address and is never given the approval link, the
session or the address of a picture. It also builds for the web.

| Type | Shows |
| --- | --- |
| `SignInDialog` | The code to compare with the browser page, the time left, and what went wrong |
| `IdentityDialog` | "Is this you?", asked before a sign-in is saved |
| `AccountPage` | The account page of an app's Preferences, signed in or out |
| `AccountRow` | The account, its credits and its notice, for a panel |
| `SignOutDialog` | The question before signing out, and the choices when ArtCraft cannot be reached |
| `LibraryPanel` | The person's own pictures and folders, for a dock tab |
| `GeneratePanel` | The panel that makes a picture from a description, with its price, its progress and the recent pictures |
| `SendDialog` | The question before a description is sent for the first time, with how long the permission lasts |
| `StopWaitingDialog` | The question before the app stops waiting for a picture |
| `NewTryDialog` | The question before a new try, when the first one may have been charged |
| `QuitDialog` | The question before quitting while a picture is being made or is not private yet |
| `PermissionRow` | The permission to send descriptions, for the account page |

## The page and the row

Keep one `AccountNotices` for the whole app and give it to every page, row and panel. A notice is then announced once, however
many panels show it.

```rust
let action = AccountPage::new(APP_NAME, &account, Installation::Shared, &mut notices).show(ui);
match action {
    Some(AccountAction::SignIn) => {
        dialogs.open_child(SignInDialog::new(APP_NAME), preferences);
    }
    Some(AccountAction::Refresh) => start_reading_the_balance(),
    Some(AccountAction::Open(page)) => open_in_browser(address_of(page)),
    _ => {}
}
```

Set `SignedIn::refreshing` from the pass after `AccountAction::Refresh` until the reading ends. The end of a reading that
the person asked for with Refresh is announced, a failed one too. If the app does not set it, the balance known half a second
after the press is announced.

After `AccountAction::TryAgain`, call `AccountNotices::still_locked()` when the password storage still does not let the
app read the sign-in. The notice is then announced again.

## Signing in

1. Open a `SignInDialog`, ask ArtCraft for a code and open the browser.
2. Call `set_stage(SignInStage::Waiting(Approval::new(code, left)))` once. The dialog counts down by itself and stops
   with `SignInProblem::Expired`. Give the stage again only when it changes. `current()` has the time still left. Use
   `Approval::without_code(left)` for a sign-in with Craft ID, which has no code to compare.
3. After each `DialogHost::run`, act on `take_request()`.
4. When the approval arrives, cancel the dialog and open an `IdentityDialog`. Save the sign-in on `DialogResult::Ok`, and
   end the session on `DialogResult::Cancel`.

## Signing out

After each `DialogHost::run`, act on `SignOutDialog::take_request()`, then call one of these:

| Method | When |
| --- | --- |
| `finish()` | The sign-in is gone |
| `unreachable()` | ArtCraft could not be reached |
| `not_removed()` | This computer did not remove the saved sign-in |

Open the dialog with `not_private(true)` when a picture of the account is not private yet.

## Generate Image

Show a `GeneratePanel` in a dock tab named by `ArtCraftWords::generate_title`. The app keeps one `Draft`, which the panel
edits, and fills in a `GenerateView`.

```rust
let mut view = GenerateView::new(today);
view.models = Models::Ready(models);
view.price = Price::Known(5);
let action = GeneratePanel::new(APP_NAME, &account, &view, &mut draft, &mut notices).show(ui);
match action {
    Some(GenerateAction::Changed) => ask_for_the_price(&draft),
    Some(GenerateAction::Generate { credits, .. }) => check_the_price_and_send(credits),
    Some(GenerateAction::Place(picture)) => place(picture),
    _ => {}
}
```

1. On `GenerateAction::Changed` ask for the price of the new settings, and set `view.price` to `Price::Checking` until it
   arrives. Fill in the shape and the size that the panel cleared because the new model does not have them.
2. On `GenerateAction::Generate` set `view.work` to `Work::Sending` and check the price again. When it is another one, set
   `Price::changed` and send nothing. When the person has not allowed sending, open a `SendDialog` first.
   Whenever nothing is sent, because the price changed, the person canceled the `SendDialog` or the app cannot start the
   picture, set `view.work` back to `Work::Idle`. The form comes back with the description and the settings.
   The panel reports no `Generate` for half a second after a press, after a price came or changed, after the panel came
   into view, and after the button could not be pressed or a dialog or a menu stood over the panel. A press that begins
   in that time does not count.
3. Set `view.work` to `Work::making` with the picture's id in the list, then to `Work::finished`, `Work::not_saved` or
   `Work::failed`. When no answer arrived, set `Work::Unsure`: the panel then asks the person whether ArtCraft started the
   picture, and Generate waits for the answer.
4. When ArtCraft still cannot be reached after `GenerateAction::RetryConnection`, call
   `AccountNotices::still_out_of_reach()`. The notice is then announced again.
5. On `GenerateAction::TryAgain`, put the description and the settings of that picture of the list into the `Draft`. Set
   `view.can_trace` to `false` in an app that cannot trace.
6. On `GenerateAction::CheckAgain`, set `looking` of the `Question` while you read the account, and `searched` only when
   that worked.
7. Set `view.credit` for the notices about credits. Set `CreditNews::used` when a picture finishes, and `None` when the
   next one starts: that one is charged at its start, and a lower balance would count as another finished picture. The
   panel reports `GenerateAction::LowShown` when it showed that the credits are low.

The `StopWaitingDialog`, `NewTryDialog` and `QuitDialog` finish with the answer of the person. `NewTryDialog` stays open
after Get Help: act on `take_request()` after each `DialogHost::run`.

## The library

`LibraryPanel` shows a `LibraryView`: the folders, the pictures read so far, and where reading and placing stand. The app
changes the view and does the work that each `LibraryAction` asks for. Keep one `LibraryState` for each panel.

```rust
if let Some(action) = LibraryPanel::new(APP_NAME, &account, &view, &mut state, &mut notices).show(ui) {
    library.start(action, &mut view);
}
for id in state.take_wanted() {
    library.load_small(id);
}
```

- Give the pictures each once and in the order of the list, and the folders by name, each followed by the ones inside it.
- Change the view before the next pass after an action: `stage` to `Loading` or `LoadingMore` for a reading, and `placing`
  to `Downloading` for `Place`. The panel announces what the view holds in the next pass as the answer.
- `take_wanted` lists the pictures in view that have no small version yet, each one once. Answer each with `give`, or with
  `forget` when the app stops loading it. The panel keeps 200 small pictures, or as many as there are tiles in view when
  that is more, and asks again for one that it no longer has. An answer that is not awaited is dropped.
- When the person signs out or another account signs in, call `LibraryState::follow_account` and empty the `LibraryView`.
  The panel also calls it while it is shown.
- Set `unreadable` to how many pictures of the list the app could not read, so that the panel says it.
- When a folder is gone, set `shown` to `AllPictures` and `folder_gone` to `true`. Set `folder_gone` to `false` after the
  next `Show` or `Refresh`.

## Automation

A press that an automation client injected is not reported, and automation cannot confirm these dialogs. A press through a
screen reader, voice control or an on-screen keyboard is reported. An injected press can cancel a dialog, choose Not Me,
dismiss a notice, refresh the credits, and fill in the form of the Generate Image panel. It cannot press Generate, answer
a question about a picture, or place one.

The accessibility tree of the window holds the names of the pictures and folders in the library panel. It also holds the
description in the form of the Generate Image panel and the descriptions of the recent pictures. An app that lets
automation inspect its window has to leave both panels out of what it reports.

## Features

| Feature | Adds |
| --- | --- |
| `screen-testing` | `testing::register`, with the framework's fixtures |
| `suite` | The stories |
