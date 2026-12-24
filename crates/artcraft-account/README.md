# craft-artcraft-account

The ArtCraft account for the Craft apps: signing in through the browser, checking the session, reading
the credit balance and signing out. The crate has no user interface and does not open a browser. The app
does both. It builds for the desktop and not for the web.

## Use

```rust,no_run
use craft_artcraft_account::{
    AccountConfig, ArtCraftAccount, CancelToken, CreditNotice, Session, SuiteStore, credit_notice,
};

fn sign_in(is_this_you: fn(&str) -> bool, open: fn(&str)) -> Result<(), Box<dyn std::error::Error>> {
    let account = ArtCraftAccount::new(AccountConfig::default())?;
    let store = SuiteStore::open();
    store.usable()?;
    if Session::load(&store)?.is_none() {
        let request = account.start_sign_in()?;
        println!("The browser shows the code {}", request.code());
        open(request.link().expose());

        let cancel = CancelToken::new(); // A clone belongs to the dialog's Cancel button.
        let Ok(found) = request.wait(&cancel, &mut |_state| {}) else {
            return Ok(());
        };
        if !is_this_you(&found.account().username) {
            // An error holds the session, to try again.
            let _ = found.reject();
            return Ok(());
        }
        if let Err(failed) = found.confirm(&store) {
            return Err(failed.error.into());
        }
    }
    if let Some(session) = Session::load(&store)? {
        let credits = account.credits(&session)?;
        if let CreditNotice::NotEnough { missing } = credit_notice(Some(credits.total), Some(5)) {
            println!("{missing} credits short of a picture");
        }
    }
    Ok(())
}
```

Every call blocks, some for minutes. Run them away from the interface thread.

## Rules for an app

- Offer signing in and out to the person only. Scripts, recorded actions, plug-ins, the control channel
  and automation clients must not reach these calls.
- Show `SignInEnded::still_open`, `SignInEnded::maybe_open`, `SaveFailed::still_open`,
  `SaveFailed::not_restored` and `Confirmed::replaced` when they are set. Each names a session that is, or
  may be, still open on the server.
- Call `UnconfirmedSignIn::reject` when the person says the account is not theirs. Dropping the value makes
  one attempt to end the session and does not report a failure.
- Drop the log target `ureq_proto::util` in the app's logger. The HTTP client writes raw bytes there at trace
  level. The crate sends nothing while that target is recorded.
- Buying credits, plans and account settings are pages on the website. `WebPage` has their addresses.

## Where the sign-in is kept

`SuiteStore` keeps one ArtCraft account in [`craft-suite-account`](../suite-account): the list in the suite
folder and the session in the operating system's keychain. An ArtCraft sign-in or sign-out leaves the account
of every other service, such as cloud storage, as it is, and the reverse.

A change reads, writes and reads back, and a failed one puts the earlier sign-in back. All of that happens
under the lock file `artcraft-sign-in.lock` in the suite folder, which every app that uses `SuiteStore`
takes. A sign-in that another app saves at the same time is not overwritten. An app waits up to 30 seconds
for the lock and then gives an error of kind `Storage`.

When `Session::load` gives an error of kind `Damaged`, `ArtCraftAccount::forget_unreadable` removes the
sign-in, and the person signs in again.

An app that keeps the sign-in elsewhere implements `SignInStore`.

## Network

Requests go through the HTTP proxy that the environment variables name, such as `HTTPS_PROXY`. SOCKS proxies and
a proxy set only in the system's settings are not supported. A service on this computer is asked without a
proxy. Certificates are checked by the operating system.

## Testing an app

`AccountConfig::new` accepts the ArtCraft service and addresses on this computer such as
`http://127.0.0.1:8080`, so a test can answer from its own server. `AccountConfig::clock` takes a test clock.

Do not use `SuiteStore::open` with a test server: it reads and replaces the person's own sign-in. Use
`SuiteStore::new` over a `craft_suite_account::Store` with a temporary folder and its `Memory` token store.
