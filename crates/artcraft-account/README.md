# craft-artcraft-account

The ArtCraft account for the Craft apps: signing in through the browser, checking the session, reading
the credit balance, listing and downloading the person's own pictures, and signing out. The crate has no
user interface and does not open a browser. The app does both. It builds for the desktop and not for the web.
The feature `generate` adds making a picture from a description.

## Use

```rust,no_run
use craft_artcraft_account::{
    AccountConfig, ArtCraftAccount, CancelToken, CreditNotice, Session, StillOpen, SuiteStore, credit_notice,
};

/// An app shows this with a button that calls `end`.
fn try_again(open: Option<StillOpen>) {
    if let Some(Err(still)) = open.map(StillOpen::end) {
        println!("A session is still open at ArtCraft: {}", still.error());
    }
}

fn sign_in(is_this_you: fn(&str) -> bool, open: fn(&str)) -> Result<(), Box<dyn std::error::Error>> {
    let account = ArtCraftAccount::new(AccountConfig::default())?;
    let store = SuiteStore::open();
    store.usable()?;
    if Session::load(&store)?.is_none() {
        let request = account.start_sign_in()?;
        println!("The browser shows the code {}", request.code());
        open(request.link().expose());

        let cancel = CancelToken::new(); // A clone belongs to the dialog's Cancel button.
        let found = match request.wait(&cancel, &mut |_state| {}) {
            Ok(found) => found,
            Err(ended) => {
                if ended.maybe_open {
                    println!("A session may still be open at ArtCraft");
                }
                try_again(ended.still_open);
                return Ok(());
            }
        };
        if !is_this_you(&found.account().username) {
            try_again(found.reject().err());
            return Ok(());
        }
        match found.confirm(&store) {
            Ok(confirmed) => try_again(confirmed.replaced),
            Err(failed) => {
                try_again(failed.still_open);
                if let Some(lost) = failed.not_restored {
                    // `lost.earlier` may still be in use, so ask before ending it.
                    println!("The earlier sign-in may be gone: {}", lost.error);
                }
                return Err(failed.error.into());
            }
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

## The two ways to sign in

`AccountConfig::sign_in` says which way the next sign-in goes:

- `SignInWay::Website`, the default, opens the approval page of the ArtCraft website. The person compares its code
  with the one from `PendingSignIn::code`.
- `SignInWay::CraftId` opens Craft ID (OAuth 2.0 authorization code with PKCE and OpenID Connect). The browser comes
  back to a free port on `127.0.0.1`, so there is no code to compare, and `PendingSignIn::code` is empty.

The other calls are the same for both: `wait`, "Is this you?", `confirm`, `reject`, `sign_out` and `cancel`.

`AccountConfig::sign_in` is the only switch, and an app sets it in code. `ArtCraftAccount::sign_in_way` gives the
choice back, and `PendingSignIn::way` gives the way of one sign-in. A user interface shows a code only for a
`PendingSignIn` that has one (`Approval::without_code` in [`craft-artcraft-ui`](../artcraft-ui)).

### Before an app uses Craft ID

Two things have to be registered at Craft ID. The crate has neither built in, and it does not check that they exist:

1. The app, as a public native client: authorization code with PKCE (S256), refresh tokens, no client secret, and a
   redirect address on `127.0.0.1` with a fixed path and any port. `CraftIdClient::client_id` and
   `CraftIdClient::callback_path` take its values.
2. The ArtCraft API, as a resource that access tokens can be asked for, with its scopes. `CraftIdClient::resource` and
   `CraftIdClient::scopes` take its values. The API itself has to accept these access tokens, which it gets in the
   `Authorization` header in place of the website's `session` header.

Until both exist, leave `AccountConfig::sign_in` at `SignInWay::Website`. Without `AccountConfig::craft_id`,
`start_sign_in` gives `ErrorKind::Internal` for `SignInWay::CraftId` and sends nothing.

```rust,no_run
use craft_artcraft_account::{AccountConfig, CraftIdClient, SignInWay, SuiteStore};
use std::sync::Arc;

fn config(use_craft_id: bool) -> AccountConfig {
    let store = Arc::new(SuiteStore::open());
    let mut client = CraftIdClient::new("My App", "registered-client", "/callback", "https://resource.example", store);
    client.scopes = vec!["registered-scope".to_owned()];
    let mut config = AccountConfig::default();
    config.sign_in = if use_craft_id { SignInWay::CraftId } else { SignInWay::Website };
    config.craft_id = Some(client);
    config
}
```

### What a saved sign-in records

- Both ways save the account's identifier and name.
- A website sign-in also saves the session.
- A Craft ID sign-in also saves the access token, the refresh token, when the access token was asked for and when it
  ends, the refresh token's state (`ready`, `sent` or `unsure`), how often the tokens were renewed, an identifier of
  the session, and the client and resource the tokens were given to. The text starts with `craft-id:`. An app with
  another registration renews and ends the session with the saved client and resource.
- `Session::way` and `SavedSignIn::way` read the way from this text, so a saved sign-in goes on working after a switch.
  Keep `AccountConfig::craft_id` set while the website is the way: a saved Craft ID sign-in needs it.

On Windows the credential store takes at most 1,280 characters of saved text, so when longer tokens put the text over
that limit, `confirm` reports that the sign-in could not be saved and ends it.

### Tokens

- The access token of Craft ID lasts a few minutes. A call renews it first if it has less than 30 seconds left or
  the clock was set back. It saves the new tokens in `CraftIdClient::store`, which has to be the store the sign-in
  was confirmed in. One app renews at a time.
  The store marks the refresh token `sent` before the request. When the new tokens cannot be saved, the running app
  keeps them for the next renewal or sign-out, even if it loads the session again. Other apps skip renewal with a
  `sent` token. Once the access token ends, other apps report a storage error until the renewed sign-in is saved
  or the person signs in again.
- A lost renewal answer leaves the token `unsure`. The next renewal tries it again. If Craft ID already renewed it,
  using it again ends the session there. Other failures restore the earlier state, and `invalid_grant` restores
  `ready` because the session has ended. A sign-out with a `sent` or `unsure` token asks Craft ID to revoke it and
  keeps the saved sign-in even after a 200 response, since the session may still be open.
- The ID token has to have a signature of the issuer's published keys (RS256), and the right issuer, audience, nonce
  and time. A sign-in that fails this is ended at Craft ID.

## The library

`ArtCraftAccount::library` gives the pictures and folders of the signed-in person. It only reads: there is no
call to delete, move, rename or upload.

```rust,no_run
use craft_artcraft_account::{ArtCraftAccount, CancelToken, Error, LibraryView, Session};

fn newest(account: &ArtCraftAccount, session: &Session, cancel: &CancelToken) -> Result<(), Error> {
    let library = account.library(session);
    let mut page = library.first_page(&LibraryView::AllPictures, cancel)?;
    for picture in &page.pictures {
        println!("{:?} {:?}", picture.title, picture.created);
        let _tile = library.thumbnail(picture, cancel)?; // `None` for a WebP picture
    }
    if let Some(next) = &page.next {
        page = library.next_page(next, cancel)?;
    }
    if let Some(picture) = page.pictures.first() {
        let _file = library.download(picture, cancel)?;
    }
    for folder in library.folders(cancel)? {
        println!("{}{}", "  ".repeat(folder.depth), folder.name);
        library.first_page(&LibraryView::Folder(folder.id), cancel)?;
    }
    Ok(())
}
```

- A page has up to 60 new pictures, newest first. Pictures that an earlier page gave are left out. An answer with
  more than 60 entries gives `ErrorKind::Provider`.
- A page can have no pictures and a `next`: the call read five pages with nothing to show, and the list goes
  on. The library or the folder is empty when the first page has neither, and `unreadable` is 0.
- `folders` lists up to 10,000 folders and gives `ErrorKind::Provider` when there are more. A list of pictures or
  folders gives the same error when the server leads back to a page it gave before. Start such a list again from
  the first page.
- `ErrorKind::Auth` means that the session has ended. A list alone does not show that, so `first_page` checks
  the session each time, and `next_page` and `folders` when the last check is more than a minute old.
- `ErrorKind::Network`, `ErrorKind::Provider` and `ErrorKind::RateLimited` say nothing about the session. The
  person stays signed in.
- `ErrorKind::OtherAccount` means that the session belongs to another account than the list. Clear the list
  and read the first page.
- When pictures are deleted on the website while the person reads on in `LibraryView::AllPictures`, as many of
  the next ones are missing. Read the first page again to refresh the list.
- After `CancelToken::cancel` a call ends at once with `ErrorKind::Cancelled`. A cancel is permanent, so take a
  new token for the next calls. The connection of a canceled call can stay open until its time is up, so load
  a few small pictures at a time.
- A download has up to 32 MiB and 100 megapixels, and a small picture has up to 2 MiB and 4 megapixels. Both are
  PNG, JPEG, GIF or WebP. The bytes were checked and not decoded.

## Making a picture

The module `generate`, behind the feature of the same name, sends a description to ArtCraft and saves the picture.
Each picture costs credits.

```rust,ignore
use craft_artcraft_account::generate::{Actor, Folders, JobState, Permission, Records, Settings, Submitted};

let records = Records::open(&Folders::in_suite(&store, "vectorcraft", pictures).ok_or("no suite folder")?, &person)?;
let generator = account.generator(&session, &records);

let model = &generator.models(&cancel)?[0];
let settings = Settings { model: model.id.clone(), shape: model.default_shape, size: model.default_size };
let quote = generator.quote(&settings, &cancel)?; // The button shows `quote.credits()`.

// The person read what is sent, allowed it once and pressed the button.
let approval = quote.approve(description, Some(Permission::Once), Actor::Person)?;
match generator.submit(approval, &cancel)? {
    Submitted::Started(job) => {
        let done = generator.follow(&job.id, &cancel, &mut |job| show(job))?;
        if let JobState::Ready { file } = done.state {
            place(&file);
        }
    }
    Submitted::Unsure(job) => ask_the_person(&job, &generator.candidates(&job.id, &cancel)?),
    other => explain(&other),
}
```

- `submit` asks again for the account, the price and the balance, writes the record of the picture to the disk, and
  sends one request. `NotSent` means that no request went out. A cancel while the
  connection for that request is opened is seen as soon as it is open, and the request is not sent.
- An approval works once, for 60 seconds, and for the price, the account and the settings of its quote.
- `Submitted::Unsure` means that the answer was lost or says nothing about the credits. No other picture can start
  until the person says which job it is (`Generator::adopt`) or goes on without it (`Records::allow_new_try`).
- After `Records::allow_new_try` the crate does not look for that picture again and does not mark it private. When
  ArtCraft did make it, other people may be able to see it, so tell the person before the press.
- A damaged record stays as it is and does not hold up the next picture. A record whose file the system does not give
  stops the next picture with `NotSent::Record`, and the error names the file. `JobList::unreadable` counts both, so an
  app can tell the person.
- ArtCraft can ask for a pause before the next try to mark or to download a picture. `follow` waits for it, up to an
  hour. An app that calls `advance` itself waits as long as `pause_after` says.
- Call nothing of this on an interface thread. The calls of `Records` use no network, but they use the disk and can
  wait for another window.
- `Records::forbid` takes a saved permission back. An approval with `Permission::Once` does not need one.
- Call `Generator::unfinished` when the app starts and after signing in, and `follow` each job it lists. A picture is
  marked private before it is downloaded. When marking fails, the picture is saved and `Job::private` is `Failed`.
  When ArtCraft asks for a long pause before the next try to mark it, the picture is saved first and `Job::private` is
  `NotYet`. Until it is `Private`, other people may see the picture at ArtCraft. `follow` goes on with the marking.
- `Records::unfinished` gives the same list without a session, so an app can ask at its start whether to open one.
  `Records::jobs` does not say that: it leaves out the rows the person removed, and those can have work left.
- `Records::open` deletes the record of a removed row that did not change for 30 days. One with work left stays, with
  its description, until the work is done or `Records::erase` deletes it.
- One picture is made at a time, across all windows of the app. After `Records::stop_waiting` another one can start,
  and the first is still saved.
- `download_again` and `make_private` cost no credits.
- `Folders::in_suite` keeps the records in `generated/<app>` in the suite folder. They hold the descriptions, and on
  Unix only the person can read them. The pictures go into a folder for each account under the one the app names.
- `Records::erase` deletes the descriptions of an account, for example after signing out, and returns how many records
  stay. Those are the pictures that are not done yet, for which `Records::remove` is refused, the pictures that a
  window works on at this moment, and the damaged records. The pictures and the saved permission stay. An app calls
  this and does not delete the files itself. A picture that could not be saved or marked private cannot be tried again
  without its record. `Generator::unfinished` lists the jobs with work left, so an app can tell the person before it
  deletes the records.
- A made picture has up to 128 MiB and 100 megapixels.
- `submit`, `models` and all other calls send nothing while the log records whole web addresses.

## Rules for an app

- Give `Actor::Person` only for a press by the person, also one through a screen reader. Everything else is
  `Actor::Automation`, which can approve nothing.
- Offer signing in and out and the library to the person only. Scripts, recorded actions, plug-ins, the
  control channel and automation clients must not reach these calls.
- Show `SignInEnded::still_open`, `SignInEnded::maybe_open`, `SaveFailed::still_open`,
  `SaveFailed::not_restored` and `Confirmed::replaced` when they are set. Each names a session that is, or
  may be, still open on the server.
- Call `UnconfirmedSignIn::reject` when the person says the account is not theirs. Dropping the value makes
  one attempt to end the session and does not report a failure.
- Drop the log target `ureq_proto::util` in the app's logger. The HTTP client writes raw bytes there at trace
  level. The crate sends nothing while that target is recorded.
- Keep the log target `ureq::util` below trace level. While it is on, the HTTP client writes whole web addresses
  to the log, and the crate downloads and makes no pictures. `craft_http_log::level_for` gives the level for both
  targets, and the log of `craft-platform` uses it.
- Buying credits, plans and account settings are pages on the website. `WebPage` has their addresses.

## Where the sign-in is kept

`SuiteStore` keeps one ArtCraft account in [`craft-suite-account`](../suite-account): the list in the suite
folder and the session in the operating system's keychain. An ArtCraft sign-in or sign-out leaves the account
of every other service, such as cloud storage, as it is, and the reverse.

A Craft ID sign-in has an entry of its own in that list. When an app with an earlier version of this crate signs in
through the website over a Craft ID sign-in, both entries stay and the one with the later date counts. The next
sign-out or sign-in removes the Craft ID entry, but Craft ID accepts that session until it expires.

A portable folder has its own sign-in, which its apps share. Signing in or out there leaves the installed apps
as they are, also with the same account. There are two exceptions:

- When the portable folder is a link to the installed apps' suite folder, it is the same folder, and both use one
  sign-in.
- Earlier builds kept one session for an account on each computer, for the portable folder and the installed apps
  together. The portable folder copies it when it first uses an account that such a build signed in there. When the
  installed apps have signed in to that account again since, the copy is of their newer session. When the installed
  apps use the account too, both then have one session on the server. When one of them signs out or signs in again
  and the server ends that session, it is over for both. When the server can't be reached, the session can stay open.

A change reads, writes and reads back, and a failed one puts the earlier sign-in back. All of that happens
under the lock file `artcraft-sign-in.lock` in the suite folder, which every app that uses `SuiteStore`
takes. A sign-in that another app saves at the same time is not overwritten. An app waits up to 30 seconds
for the lock and then gives an error of kind `Storage`.

When `Session::load` gives an error of kind `Damaged`, `ArtCraftAccount::forget_unreadable` removes the
sign-in, and the person signs in again.

An app that keeps the sign-in elsewhere implements `SignInStore`.

## Network

Requests go through the HTTP proxy that the environment variables name, such as `HTTPS_PROXY`. SOCKS proxies and
a proxy set only in the system's settings are not supported. When `ALL_PROXY` names a SOCKS proxy, `HTTPS_PROXY`
is not used either. A service on this computer is asked without a proxy. The operating system checks the
certificates.

## Testing an app

`AccountConfig::new` accepts the ArtCraft service and addresses on this computer such as
`http://127.0.0.1:8080`, so a test can answer from its own server. `AccountConfig::clock` takes a test clock.
With such an address, pictures are downloaded from this computer only. `CraftIdClient::issuer` then has to be on this
computer too.

Do not use `SuiteStore::open` with a test server: it reads and replaces the person's own sign-in. Use
`SuiteStore::new` over a `craft_suite_account::Store` with a temporary folder and its `Memory` token store.
