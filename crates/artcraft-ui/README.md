# craft-artcraft-ui

The ArtCraft account screens the Craft apps share. The screens take plain data and report the button pressed. The crate
makes no network request, opens no address and is never given the approval link or the session. It also builds for the
web.

| Type | Shows |
| --- | --- |
| `SignInDialog` | The code to compare with the browser page, the time left, and what went wrong |
| `IdentityDialog` | "Is this you?", asked before a sign-in is saved |
| `AccountPage` | The account page of an app's Preferences, signed in or out |
| `AccountRow` | The account, its credits and its notice, for a panel |
| `SignOutDialog` | The question before signing out, and the choices when ArtCraft cannot be reached |

## The page and the row

Keep one `AccountNotices` for the whole app and give it to every page and row. A notice is then announced once, however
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
   with `SignInProblem::Expired`. Give the stage again only when it changes. `current()` has the time still left.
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

## Automation

A press that an automation client injected is not reported, and automation cannot confirm these dialogs. A press through a
screen reader, voice control or an on-screen keyboard is reported. An injected press can cancel a dialog, choose Not Me,
or dismiss a notice.

## Features

| Feature | Adds |
| --- | --- |
| `screen-testing` | `testing::register`, with the framework's fixtures |
| `suite` | The stories |
