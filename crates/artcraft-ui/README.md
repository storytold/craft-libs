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
| `LibraryPanel` | The person's own pictures and folders, for a dock tab |

## The page and the row

Keep one `AccountNotices` for the whole app and give it to every page, row and library panel. A notice is then announced once, however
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
or dismiss a notice.

The names of the pictures and folders are in the accessibility tree of the window. An app that lets automation inspect its
window has to leave the library panel out of what it reports.

## Features

| Feature | Adds |
| --- | --- |
| `screen-testing` | `testing::register`, with the framework's fixtures |
| `suite` | The stories |
