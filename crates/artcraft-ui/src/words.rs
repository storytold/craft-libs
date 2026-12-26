//! The words of the account screens.

craft_ui::words! {
    /// The words of the account screens, English by default. `{app}` is the app's name, `{name}` the account's
    /// ("@mira"), `{credits}` a number of credits with its unit ("512 credits").
    #[non_exhaustive]
    pub struct ArtCraftWords {
        /// The title of the account page, for the list of Preferences pages.
        page_title: "artcraft.pageTitle" = "ArtCraft Account";
        /// A balance.
        credits: count "artcraft.credits" = "{n} credit" | "{n} credits";
        credits_loading: "artcraft.creditsLoading" = "Checking your credits...";
        credits_unknown: "artcraft.creditsUnknown" = "Credits not available";
        refresh: "artcraft.refresh" = "Refresh";
        refresh_tip: "artcraft.refreshTip" = "New credits can take a few minutes to appear.";
        buy: "artcraft.buy" = "Buy Credits on Website";
        buy_tip: template "artcraft.buyTip" = "{app} uses {name}. Credits bought in another account do not appear here.";
        check_website: template "artcraft.checkWebsite" = "Before you buy, check that the website is signed in as {name}. Credits go to the account that is signed in there.";
        signed_in_as: template "artcraft.signedInAs" = "Signed in as {name}";
        sign_out_open: "artcraft.signOutOpen" = "Sign Out...";
        website: "artcraft.website" = "Open ArtCraft Website";
        on_website: "artcraft.onWebsite" = "Plans, payments and account settings are on the website.";
        help: "artcraft.help" = "Get Help";
        create_account: "artcraft.createAccount" = "Create Account";
        opens_browser: "artcraft.opensBrowser" = "Opens a page in your browser.";
        invite: "artcraft.invite" = "Sign in to use your ArtCraft account and your credits.";
        sign_in: "artcraft.signIn" = "Sign In with Browser";
        page_note: "artcraft.pageNote" = "Changes on this page happen right away. Cancel does not undo them.";
        agents_before: "artcraft.agentsBefore" = "To let AI agents use this window, see ";
        agents_link: "artcraft.agentsLink" = "AI Integrations";
        agents_after: "artcraft.agentsAfter" = ".";
        web_only: "artcraft.webOnly" = "Making pictures and your ArtCraft library are available in the desktop app.";
        get_desktop: "artcraft.getDesktop" = "Get the Desktop App";

        shared: "artcraft.shared" = "This sign-in is shared by the Craft apps on this computer.";
        shared_copy: template "artcraft.sharedCopy" = "This sign-in is used only by this copy of {app}.";
        shared_folder: "artcraft.sharedFolder" = "This sign-in is shared by the Craft apps in the same portable folder.";

        signed_out: "artcraft.signedOut" = "You were signed out of ArtCraft.";
        not_accepted: "artcraft.notAccepted" = "ArtCraft did not accept your saved sign-in. Sign in again.";
        balance_unknown: "artcraft.balanceUnknown" = "Your credit balance is not available right now.";
        /// `{time}` is a time of day.
        balance_unknown_last: template "artcraft.balanceUnknownLast" = "Your credit balance is not available right now. The last known balance was {credits} at {time}.";
        /// `{date}` and `{time}` are the day and the time of day of the reading.
        balance_unknown_dated: template "artcraft.balanceUnknownDated" = "Your credit balance is not available right now. The last known balance was {credits} on {date} at {time}.";
        other_app: "artcraft.otherApp" = "You signed in from another Craft app.";
        use_another: "artcraft.useAnother" = "Use Another Account...";
        locked: template "artcraft.locked" = "{app} could not open your saved sign-in. Unlock your computer's password storage, then try again.";
        sign_in_again: "artcraft.signInAgain" = "Sign In Again";
        try_again: "artcraft.tryAgain" = "Try Again";

        sign_in_title: "artcraft.signInTitle" = "Sign In to ArtCraft";
        opening: "artcraft.opening" = "Opening your browser...";
        approve: "artcraft.approve" = "Approve the sign-in in your browser.";
        /// The line right above the code.
        check_code: "artcraft.checkCode" = "Check that the page shows this code:";
        waiting: "artcraft.waiting" = "Waiting for your approval...";
        /// `{time}` is a clock ("19:42").
        time_left: template "artcraft.timeLeft" = "{time} left";
        one_minute: "artcraft.oneMinute" = "1 minute left to approve the sign-in.";
        /// `{page}` is the name the browser page gives the app.
        page_name: template "artcraft.pageName" = "The page calls this app {page}.";
        open_again: "artcraft.openAgain" = "Open Page Again";
        copy_link: "artcraft.copyLink" = "Copy Link";
        new_for_all: "artcraft.newForAll" = "All Craft apps on this computer will use the new account.";
        new_for_copy: template "artcraft.newForCopy" = "This copy of {app} will use the new account.";
        new_for_folder: "artcraft.newForFolder" = "The Craft apps in the same portable folder will use the new account.";

        browser_closed: "artcraft.browserClosed" = "Your browser did not open. Copy the link and open it in a browser on this computer. Do not send this link to anyone.";
        interrupted: "artcraft.interrupted" = "The connection was interrupted. Trying again...";
        declined: "artcraft.declined" = "The sign-in was declined in the browser. You are not signed in.";
        expired: "artcraft.expired" = "This sign-in request expired.";
        unreachable: template "artcraft.unreachable" = "{app} could not reach ArtCraft. Check your connection and try again.";
        not_responding: "artcraft.notResponding" = "ArtCraft is not responding right now. Try again in a few minutes.";
        too_many: "artcraft.tooMany" = "Too many sign-in attempts from this network. Wait a minute, then try again.";
        no_storage: template "artcraft.noStorage" = "{app} found no secure place to keep your sign-in. Install or unlock a keyring such as GNOME Keyring or KWallet, then try again.";
        not_ended: "artcraft.notEnded" = "The sign-in was approved just as you canceled, and it could not be ended. Try again when you are online.";
        not_saved: "artcraft.notSaved" = "This computer could not save your sign-in, so you are not signed in.";
        unknown_address: template "artcraft.unknownAddress" = "ArtCraft sent an address that {app} does not recognize, so it was not opened.";
        old_not_ended: "artcraft.oldNotEnded" = "The old account is signed out here, but ArtCraft could not be told. Try again when you are online.";

        identity_title: "artcraft.identityTitle" = "Is this you?";
        browser_signed_in: "artcraft.browserSignedIn" = "The browser signed in as";
        /// What a screen reader is told when the approval arrives.
        approved_as: template "artcraft.approvedAs" = "The browser signed in as {name}.";
        not_you: "artcraft.notYou" = "If you do not know this account, choose Not Me. Nothing has been saved yet.";
        not_me: "artcraft.notMe" = "Not Me";
        go_on: "artcraft.continue" = "Continue";

        sign_out_title: "artcraft.signOutTitle" = "Sign out of ArtCraft?";
        sign_out_shared: "artcraft.signOutShared" = "This signs out every Craft app on this computer.";
        sign_out_copy: template "artcraft.signOutCopy" = "This signs out this copy of {app}.";
        sign_out_folder: "artcraft.signOutFolder" = "This signs out every Craft app in the same portable folder.";
        stays: "artcraft.stays" = "Your credits and pictures stay in your account.";
        still_making: "artcraft.stillMaking" = "A picture is still being made. It will finish, and you can get it after you sign in again.";
        forget: "artcraft.forget" = "Also remove this account's descriptions and picture list from this computer";
        forget_tip: "artcraft.forgetTip" = "This does not delete picture files from the Pictures folder.";
        sign_out: "artcraft.signOut" = "Sign Out";
        /// The title while the app signs out.
        signing_out_title: "artcraft.signingOutTitle" = "Signing Out of ArtCraft";
        signing_out: "artcraft.signingOut" = "Signing out...";
        sign_out_unreachable: "artcraft.signOutUnreachable" = "ArtCraft could not be reached. Try again when you are online to sign out completely.";
        not_removed: "artcraft.notRemoved" = "This computer could not remove your sign-in, so it is still saved here. Unlock the password storage or allow access, then try again.";
        remove_here: "artcraft.removeHere" = "Remove from This Computer";
        /// The button under `remove_warning`, which has said what is removed and from where.
        remove_sign_in: "artcraft.removeSignIn" = "Remove Sign-In";
        remove_warning: "artcraft.removeWarning" = "This computer will forget your sign-in. If you think someone else has used your account, reset your ArtCraft password. That signs out every device.";
        /// When a picture of the account is not private yet: in the sign-out dialog, and in the panel afterwards.
        left_visible: "artcraft.leftVisible" = "Other people may be able to see your new picture until you sign in here again and it is made private.";

        /// The name of the panel that makes pictures, for its tab.
        generate_title: "artcraft.generateTitle" = "Generate Image";
        generate_invite: "artcraft.generateInvite" = "Make a picture from a description.";
        generate_invite_more: "artcraft.generateInviteMore" = "You need an ArtCraft account. Each picture costs credits, and you see the price first.";
        about_credits: "artcraft.aboutCredits" = "About Credits";
        placed_as_images: "artcraft.placedAsImages" = "Pictures are placed as images. Use Image Trace to turn them into paths.";
        /// In an app that cannot trace.
        placed_only: "artcraft.placedOnly" = "Pictures are placed as images.";
        signed_out_pictures: "artcraft.signedOutPictures" = "You are signed out of ArtCraft. Sign in to see your credits and make pictures.";
        /// Beside Buy Credits on Website in a panel.
        check_website_short: template "artcraft.checkWebsiteShort" = "Check that the website is signed in as {name}.";
        /// `{time}` is a time of day.
        credits_last: template "artcraft.creditsLast" = "{credits}, last checked {time}";
        offline: template "artcraft.offline" = "You are offline. Making pictures and opening your ArtCraft library need a connection. The rest of {app} works as usual.";
        offline_short: "artcraft.offlineShort" = "You are offline.";
        service_silent: "artcraft.serviceSilent" = "ArtCraft is not responding right now. Your credits and pictures are safe. Try again in a few minutes.";
        service_silent_short: "artcraft.serviceSilentShort" = "ArtCraft is not responding right now.";
        dismiss_credit: "artcraft.dismissCredit" = "Dismiss credit notice";

        describe: "artcraft.describe" = "Describe the picture";
        too_long: count "artcraft.tooLong" = "The description is {n} character too long." | "The description is {n} characters too long.";
        model: "artcraft.model" = "Model";
        shape: "artcraft.shape" = "Shape";
        size: "artcraft.size" = "Size";
        square: "artcraft.square" = "Square";
        choose: "artcraft.choose" = "Choose...";
        models_loading: "artcraft.modelsLoading" = "Loading models...";
        models_failed: "artcraft.modelsFailed" = "The model list could not be loaded.";
        model_gone: "artcraft.modelGone" = "This model is no longer offered. Choose another.";

        generate: "artcraft.generate" = "Generate";
        generate_for: template "artcraft.generateFor" = "Generate for {credits}";
        /// The price, when the balance is not known.
        price_alone: template "artcraft.priceAlone" = "{credits}.";
        /// `{left}` is a number.
        price_left: template "artcraft.priceLeft" = "{credits}. You will have {left} left.";
        price_checking: "artcraft.priceChecking" = "Checking the price...";
        price_unavailable: "artcraft.priceUnavailable" = "The price is not available right now, so nothing was sent.";
        /// `{was}` is a number.
        price_changed: template "artcraft.priceChanged" = "The price changed from {was} to {credits}.";
        need_more: count "artcraft.needMore" = "You need {n} more credit." | "You need {n} more credits.";
        first_time: template "artcraft.firstTime" = "Other people may be able to see a new picture for a short time, until {app} makes it private.";
        one_at_a_time: "artcraft.oneAtATime" = "One picture is being made. You can start another when it finishes.";
        /// Why Generate is disabled, for its tooltip and a screen reader.
        describe_first: "artcraft.describeFirst" = "Describe the picture first.";
        choose_first: "artcraft.chooseFirst" = "Choose a model, a shape and a size first.";
        answer_first: "artcraft.answerFirst" = "Answer the question about your last picture first.";
        no_records: template "artcraft.noRecords" = "{app} cannot keep a record of pictures on this computer, so it cannot make one.";
        record_disk_full: template "artcraft.recordDiskFull" = "This picture could not be started, because {app} could not save its record. Nothing was charged. Free some space and try again.";
        record_folder: template "artcraft.recordFolder" = "This picture could not be started, because {app} could not save its record. Nothing was charged. Check that {app} can write to its settings folder.";

        /// `{balance}` and `{more}` are numbers.
        not_enough: template "artcraft.notEnough" = "This picture costs {credits} and you have {balance}. You need {more} more.";
        smaller_size: "artcraft.smallerSize" = "A smaller size may cost less.";
        picture_ready: template "artcraft.pictureReady" = "Your picture is ready. It used {credits}.";
        pictures_ready: template "artcraft.picturesReady" = "{count} pictures are ready. They used {credits}.";
        have_left: template "artcraft.haveLeft" = "You have {left} left.";
        /// `{pictures}` is `more_pictures`.
        have_left_for: template "artcraft.haveLeftFor" = "You have {left} left, enough for {pictures} at these settings.";
        more_pictures: count "artcraft.morePictures" = "{n} more picture" | "{n} more pictures";
        /// `{pictures}` is `some_pictures`.
        credits_low: template "artcraft.creditsLow" = "You have {credits} left, enough for {pictures} at these settings.";
        some_pictures: count "artcraft.somePictures" = "{n} picture" | "{n} pictures";

        making: "artcraft.making" = "Making your picture...";
        charged_at_start: count "artcraft.chargedAtStart" = "{n} credit was charged when this started." | "{n} credits were charged when this started.";
        in_background: "artcraft.inBackground" = "Continue in Background";
        stop_waiting: "artcraft.stopWaiting" = "Stop Waiting";
        /// The name of the finished picture for a screen reader.
        new_picture: "artcraft.newPicture" = "Your new picture";
        place: "artcraft.place" = "Place";
        place_and_trace: "artcraft.placeAndTrace" = "Place and Trace";
        show_in_folder: "artcraft.showInFolder" = "Show in Folder";
        open_document: "artcraft.openDocument" = "Open a document to place the picture.";
        not_made_private: "artcraft.notMadePrivate" = "This picture could not be made private. Other people may be able to see it.";
        finished_not_saved: "artcraft.finishedNotSaved" = "The picture is finished but could not be saved. You will not be charged for trying again.";
        try_download: "artcraft.tryDownload" = "Try Download Again";
        choose_folder: "artcraft.chooseFolder" = "Choose Folder...";
        open_on_website: "artcraft.openOnWebsite" = "Open on the Website";

        failed_rules: "artcraft.failedRules" = "The model refused this description.";
        failed_rules_more: "artcraft.failedRulesMore" = "Change it and try again.";
        failed_other: "artcraft.failedOther" = "This picture could not be made.";
        failed_other_more: "artcraft.failedOtherMore" = "Try again, or choose another model.";
        failed_refused: "artcraft.failedRefused" = "ArtCraft refused this request.";
        failed_refused_more: "artcraft.failedRefusedMore" = "Change the description or the settings and try again.";
        failed_no_credits: "artcraft.failedNoCredits" = "You no longer have enough credits for this.";
        failed_no_credits_more: "artcraft.failedNoCreditsMore" = "Nothing was made and nothing was charged.";
        was_charged: template "artcraft.wasCharged" = "This picture was charged {credits} when it started. The ArtCraft team handles refunds.";
        was_charged_unknown: "artcraft.wasChargedUnknown" = "This picture was charged when it started. The ArtCraft team handles refunds.";
        if_charged: "artcraft.ifCharged" = "If your credits went down, the ArtCraft team handles the refund.";

        question_title: "artcraft.questionTitle" = "Did ArtCraft start this picture?";
        question_why: "artcraft.questionWhy" = "The answer from ArtCraft did not arrive. This picture may have been started and charged.";
        /// `{was}` and `{now}` are numbers.
        question_balance: template "artcraft.questionBalance" = "Your balance was {was}. It is now {now}.";
        question_balance_was: template "artcraft.questionBalanceWas" = "Your balance was {was}.";
        if_started: "artcraft.ifStarted" = "If ArtCraft did start it, the picture is in your ArtCraft library, and other people may be able to see it.";
        question_candidates: "artcraft.questionCandidates" = "These pictures were started in your account at about the same time:";
        question_looking: "artcraft.questionLooking" = "Looking for the picture in your account...";
        question_none: "artcraft.questionNone" = "No picture from that time was found in your account.";
        question_not_read: "artcraft.questionNotRead" = "Your account could not be checked. Check again before you answer.";
        this_is_mine: "artcraft.thisIsMine" = "This Is Mine";
        check_again: "artcraft.checkAgain" = "Check Again";
        none_of_these: "artcraft.noneOfThese" = "None of These...";

        recent: "artcraft.recent" = "Recent Pictures";
        open_folder: "artcraft.openFolder" = "Open Folder";
        recent_empty: "artcraft.recentEmpty" = "Pictures you make appear here.";
        open_library: "artcraft.openLibrary" = "Open Library on Website";
        not_listed: count "artcraft.notListed" = "{n} picture could not be listed." | "{n} pictures could not be listed.";
        /// Under a recent picture: `{when}` is its time or its date, `{model}` the model that made it.
        made_by: template "artcraft.madeBy" = "{when}, {model}";
        state_making: "artcraft.stateMaking" = "Being made";
        state_ready: "artcraft.stateReady" = "Ready";
        state_failed: "artcraft.stateFailed" = "Failed";
        state_unsure: "artcraft.stateUnsure" = "May have been charged";
        state_not_downloaded: "artcraft.stateNotDownloaded" = "Could not be downloaded";
        state_not_saved: "artcraft.stateNotSaved" = "Could not be saved";
        state_file_missing: "artcraft.stateFileMissing" = "File missing";
        state_not_private: "artcraft.stateNotPrivate" = "Not private";
        more_actions: "artcraft.moreActions" = "More Actions";
        make_private: "artcraft.makePrivate" = "Make Private";
        download_again: "artcraft.downloadAgain" = "Download Again";
        answer_question: "artcraft.answerQuestion" = "Answer the Question...";
        remove_from_list: "artcraft.removeFromList" = "Remove from List";
        file_stays: "artcraft.fileStays" = "The file stays in the folder.";

        send_title: "artcraft.sendTitle" = "Send to ArtCraft?";
        send_what: template "artcraft.sendWhat" = "{app} will send your description to ArtCraft. ArtCraft passes it to the company that runs the model.";
        send_keeps: "artcraft.sendKeeps" = "ArtCraft keeps your description and the finished picture in your account.";
        send_for: template "artcraft.sendFor" = "Send for {credits}";
        /// The name of the list of how long the permission lasts.
        send_term: "artcraft.sendTerm" = "How long this permission lasts";
        term_this_time: "artcraft.termThisTime" = "This time only";
        term_hour: "artcraft.termHour" = "For one hour";
        term_day: "artcraft.termDay" = "For one day";
        term_always: "artcraft.termAlways" = "Until I turn it off";

        stop_title: "artcraft.stopTitle" = "Stop waiting?";
        stop_text: "artcraft.stopText" = "The picture is already paid for, and stopping does not return the credits. It will be in Recent Pictures if it finishes.";
        keep_waiting: "artcraft.keepWaiting" = "Keep Waiting";

        new_try_title: "artcraft.newTryTitle" = "Allow a new try?";
        new_try_text: "artcraft.newTryText" = "A new try can be charged too. If the first try was charged, the ArtCraft team handles the refund.";
        new_try_allow: "artcraft.newTryAllow" = "Allow a New Try";

        quit_title: template "artcraft.quitTitle" = "Quit {app}?";
        quit_making: template "artcraft.quitMaking" = "A picture is still being made. It will be in Recent Pictures next time. Other people may be able to see it until {app} opens again and makes it private.";
        quit_not_private_one: template "artcraft.quitNotPrivateOne" = "A new picture is not private yet. Other people may be able to see it until {app} opens again and makes it private.";
        /// `{n}` is a number above one.
        quit_not_private_many: template "artcraft.quitNotPrivateMany" = "{n} new pictures are not private yet. Other people may be able to see them until {app} opens again and makes them private.";
        quit: "artcraft.quit" = "Quit";

        permission: "artcraft.permission" = "Permission to send to ArtCraft";
        permission_none: "artcraft.permissionNone" = "Not given";
        /// `{when}` is a time of day, or a date with one.
        permission_until: template "artcraft.permissionUntil" = "Until {when}";
        permission_always: "artcraft.permissionAlways" = "Until you turn it off";
        turn_off: "artcraft.turnOff" = "Turn Off";
    }
}
