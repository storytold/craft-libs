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
        check_website: template "artcraft.checkWebsite" = "Check that the website is signed in as {name}.";
        signed_in_as: template "artcraft.signedInAs" = "Signed in as {name}";
        sign_out_open: "artcraft.signOutOpen" = "Sign Out...";
        website: "artcraft.website" = "Open ArtCraft Website";
        on_website: "artcraft.onWebsite" = "Plans, payments and account settings are on the website.";
        help: "artcraft.help" = "Get Help";
        create_account: "artcraft.createAccount" = "Create Account";
        opens_browser: "artcraft.opensBrowser" = "Opens a page in your browser.";
        invite: "artcraft.invite" = "Sign in to see your credits and use your ArtCraft account in the Craft apps.";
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

        signed_out: "artcraft.signedOut" = "You are signed out of ArtCraft. Sign in to see your credits and make pictures.";
        not_accepted: "artcraft.notAccepted" = "ArtCraft did not accept your saved sign-in. Sign in again.";
        balance_unknown: "artcraft.balanceUnknown" = "Your credit balance is not available right now.";
        /// `{time}` is a time of day.
        balance_unknown_last: template "artcraft.balanceUnknownLast" = "Your credit balance is not available right now. The last known balance was {credits} at {time}.";
        /// `{date}` and `{time}` are the day and the time of day of the reading.
        balance_unknown_dated: template "artcraft.balanceUnknownDated" = "Your credit balance is not available right now. The last known balance was {credits} on {date} at {time}.";
        dismiss: "artcraft.dismiss" = "Dismiss credit notice";
        other_app: template "artcraft.otherApp" = "Signed in as {name} from another Craft app.";
        use_another: "artcraft.useAnother" = "Use Another Account...";
        locked: template "artcraft.locked" = "You are signed in as {name}, but this computer's password storage did not let {app} read the sign-in. Unlock it or allow access, then try again.";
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
        signing_out: "artcraft.signingOut" = "Signing out...";
        sign_out_unreachable: "artcraft.signOutUnreachable" = "ArtCraft could not be reached. Try again when you are online to sign out completely.";
        not_removed: "artcraft.notRemoved" = "This computer could not remove your sign-in, so it is still saved here. Unlock the password storage or allow access, then try again.";
        remove_here: "artcraft.removeHere" = "Remove from This Computer";
        /// The button under `remove_warning`, which has said what is removed and from where.
        remove_sign_in: "artcraft.removeSignIn" = "Remove Sign-In";
        remove_warning: "artcraft.removeWarning" = "This computer will forget your sign-in, but ArtCraft will still accept it until it expires. If someone may have copied it, reset your ArtCraft password, which signs out all devices, and check the API keys in your ArtCraft account.";
    }
}
