//! Built-in words of the shell family.

craft_ui::words! {
    /// The words of the shell family: the names of the window's regions (`appShell`), the start screen
    /// (`startScreen`), the caption buttons (`captionButton`), the title bar (`titleBar`) and the questions of the
    /// suite's theme import and removal (`suiteTheme`). The labels of the recent files' and pinned
    /// folders' commands are the commands'.
    pub struct ShellWords {
        window: "appShell.window" = "Window";
        document: "appShell.document" = "Document";
        document_tabs: "appShell.documentTabs" = "Document Tabs";
        options: "appShell.options" = "Options";
        /// The access name of the options bar grip.
        move_bar: "appShell.moveBar" = "Move bar";
        status: "appShell.status" = "Status";
        screen_mode: "appShell.screenMode" = "Screen Mode";

        new: "startScreen.new" = "New…";
        open: "startScreen.open" = "Open…";
        recent: "startScreen.recent" = "Recent";
        no_recent: "startScreen.noRecent" = "Files you open show here.";
        view: "startScreen.view" = "View";
        grid_view: "startScreen.gridView" = "Grid";
        list_view: "startScreen.listView" = "List";
        sort: "startScreen.sort" = "Sort";
        /// The button at the Recent heading's end that empties the list.
        clear_recent: "startScreen.clearRecent" = "Clear";
        sort_opened: "startScreen.sortOpened" = "Last Opened";
        sort_name: "startScreen.sortName" = "Name";
        sort_created: "startScreen.sortCreated" = "Created";
        pinned: "startScreen.pinned" = "Pinned Folders";
        no_pinned: "startScreen.noPinned" = "Pin the folders you open often.";
        /// The note on a pinned folder the app is still listing.
        looking_for_files: "startScreen.lookingForFiles" = "Looking for files…";
        /// The note on a pinned folder the app cannot list.
        folder_unavailable: "startScreen.folderUnavailable" = "Folder unavailable";
        /// The note on a pinned folder that holds no files.
        folder_empty: "startScreen.folderEmpty" = "No files";
        /// The row under a pinned folder's first files that lists the rest.
        show_more: "startScreen.showMore" = "Show more";
        /// The row under an expanded pinned folder's files that lists only the first again.
        show_less: "startScreen.showLess" = "Show less";
        /// The note on a pinned folder the app kept only the newest files of.
        newest_of: template "startScreen.newestOf" = "The newest {shown} of {total}";
        /// A pinned folder's Unpin button.
        unpin: "startScreen.unpin" = "Unpin";
        /// The accessible name of a pinned folder's Unpin part.
        unpin_folder: template "startScreen.unpinFolder" = "Unpin {name}";

        pin_folder: "startScreen.pinFolder" = "Pin Folder…";
        templates: "startScreen.templates" = "Templates";
        recent_menu: "startScreen.recentMenu" = "Recent file";
        pinned_menu: "startScreen.pinnedMenu" = "Pinned folder";
        /// The accessible name of the start screen's rail of links.
        start_links: "startScreen.links" = "Links";
        /// The title line of the opening card.
        opening: template "openingCard.title" = "Opening {name}…";
        /// The accessible name of a recent row's revealed remove part.
        remove_recent: template "startScreen.removeRecent" = "Remove {name} from Recent";
        /// The header of the recent files' column of names (`RecentRows::Columns`).
        column_name: "startScreen.columnName" = "Name";
        /// The header of the recent files' column of file formats.
        column_type: "startScreen.columnType" = "Type";
        /// The header of the recent files' column of how long ago each was opened.
        column_recent: "startScreen.columnRecent" = "Recent";
        /// The header of the recent files' column of file sizes.
        column_size: "startScreen.columnSize" = "Size";
        /// The tooltip of a recent card's badge, which shows its file's extension in capitals; also part of the card's
        /// accessible name.
        file_type: template "startScreen.fileType" = "File type: {type}";

        /// The minimize button.
        minimize: "captionButton.minimize" = "Minimize";
        /// The maximize button.
        maximize: "captionButton.maximize" = "Maximize";
        /// The maximize button while the window is maximized.
        restore: "captionButton.restore" = "Restore";
        /// The close button.
        close: "captionButton.close" = "Close";

        /// The name of the title bar.
        title_bar: "titleBar.name" = "Title Bar";
        /// The description of a title that shows the mark of unsaved changes.
        unsaved: "titleBar.unsaved" = "Unsaved changes";
        /// A document title with the mark of unsaved changes.
        unsaved_title: template "titleBar.unsavedTitle" = "{title} *";
        /// A document title with the word of unsaved changes (`UnsavedMark::Edited`).
        edited_title: template "titleBar.editedTitle" = "{title} — Edited";

        /// The title of the question after a theme was installed from the menu or a drop.
        theme_installed: "suiteTheme.installed" = "Theme installed";
        /// The installed question's message.
        theme_available: template "suiteTheme.available" = "“{name}” is now available in every Craft app.";
        /// The installed question's message when the library held the same theme already.
        theme_already: template "suiteTheme.already" = "“{name}” is already installed.";
        /// The installed question's line when the theme names an icon pack the library lacks.
        theme_missing_pack: template "suiteTheme.missingPack" = "Uses icon pack “{pack}”, which isn't installed; default icons show.";
        /// The installed question's answer that uses the theme nowhere.
        not_now: "suiteTheme.notNow" = "Not Now";
        /// The installed question's answer that uses the theme in every app.
        use_in_all_apps: "suiteTheme.useInAllApps" = "Use in All Apps";
        /// The installed question's answer that uses the theme in this app.
        use_in_app: template "suiteTheme.useInApp" = "Use in {app}";
        /// The title of the notices about a theme file that can't be installed.
        theme_not_installed: "suiteTheme.notInstalled" = "Theme not installed";
        /// A file that is no theme, with its first format error.
        not_a_theme: template "suiteTheme.notATheme" = "“{file}” isn't a Craft theme: {error}.";
        /// Any other reason an import or removal failed.
        theme_failed: template "suiteTheme.failed" = "“{name}”: {error}.";
        /// The question when the library holds another theme under the dropped one's id.
        theme_id_taken: template "suiteTheme.idTaken" = "A different theme named “{name}” is installed.";
        /// The answer that installs the dropped theme as a copy under a new id.
        keep_both: "suiteTheme.keepBoth" = "Keep Both";
        /// The title of the confirmation before a theme is removed.
        remove_theme: template "suiteTheme.removeTitle" = "Remove “{name}”?";
        /// The confirmation's message.
        remove_everywhere: "suiteTheme.removeEverywhere" = "It is deleted from the theme library, for every Craft app and for ThemeCraft.";
        /// The confirmation's answer that removes the theme.
        remove: "suiteTheme.remove" = "Remove";
        /// The title of the notice that a theme in use can't be removed.
        theme_not_removed: template "suiteTheme.notRemoved" = "“{name}” can't be removed";
        /// Who uses a theme that can't be removed.
        theme_in_use: template "suiteTheme.inUse" = "In use by {users}. Choose another theme there first.";
        /// The suite's choice among a theme's users.
        all_apps: "suiteTheme.allApps" = "All Apps";
        /// The open Appearance settings among a theme's users: their draft picks it.
        these_settings: "suiteTheme.theseSettings" = "these settings";
        /// The last two of a theme's users, after any others listed with commas.
        users_and: template "suiteTheme.usersAnd" = "{list} and {last}";
    }
}
