//! The words of the library panel.

craft_ui::words! {
    /// The words of the library panel, English by default. The words it shares with the account screens are in
    /// [`ArtCraftWords`](crate::ArtCraftWords).
    #[non_exhaustive]
    pub struct LibraryWords {
        /// The title of the panel, for its tab.
        title: "artcraftLibrary.title" = "ArtCraft Library";
        /// Whose pictures the panel shows. `{name}` is the account's name ("@mira").
        whose: template "artcraftLibrary.whose" = "{name}'s pictures";
        show: "artcraftLibrary.show" = "Show";
        all_pictures: "artcraftLibrary.allPictures" = "All Pictures";
        not_in_folder: "artcraftLibrary.notInFolder" = "Not in a Folder";
        /// The name of a folder whose name is empty, and of the shown one while the names are not known.
        folder: "artcraftLibrary.folder" = "Folder";
        folders_loading: "artcraftLibrary.foldersLoading" = "Loading folders...";
        folders_failed: "artcraftLibrary.foldersFailed" = "Folders could not be loaded.";
        folder_gone: "artcraftLibrary.folderGone" = "This folder is no longer available.";

        invite: "artcraftLibrary.invite" = "Sign in to see the pictures in your ArtCraft account.";
        loading: "artcraftLibrary.loading" = "Loading your pictures...";
        /// What a screen reader is told when pictures arrive.
        loaded: count "artcraftLibrary.loaded" = "{n} picture loaded" | "{n} pictures loaded";
        /// The list has pictures that the app could not read.
        left_out: count "artcraftLibrary.leftOut" = "{n} picture could not be read." | "{n} pictures could not be read.";
        load_more: "artcraftLibrary.loadMore" = "Load More";
        loading_more: "artcraftLibrary.loadingMore" = "Loading...";
        empty: "artcraftLibrary.empty" = "No pictures yet.";
        empty_more: "artcraftLibrary.emptyMore" = "Pictures you make or upload in ArtCraft appear here.";
        empty_outside: "artcraftLibrary.emptyOutside" = "There are no pictures outside your folders.";
        empty_folder: "artcraftLibrary.emptyFolder" = "There are no pictures in this folder.";
        empty_folder_more: "artcraftLibrary.emptyFolderMore" = "Other kinds of files are not shown.";
        /// The list has no pictures in the pages read so far, and there are more pages.
        none_so_far: "artcraftLibrary.noneSoFar" = "No pictures so far.";
        open_generate: "artcraftLibrary.openGenerate" = "Open Generate Image";
        failed: "artcraftLibrary.failed" = "Your pictures could not be loaded.";
        more_failed: "artcraftLibrary.moreFailed" = "More pictures could not be loaded.";
        busy: "artcraftLibrary.busy" = "ArtCraft is busy. Wait a minute, then try again.";
        offline: "artcraftLibrary.offline" = "You are offline. Your ArtCraft pictures need a connection.";
        offline_place: "artcraftLibrary.offlinePlace" = "You are offline. Placing a picture needs a connection.";

        /// The name of a picture that has no title.
        picture: "artcraftLibrary.picture" = "Picture";
        /// The same with the day and the time it was made.
        picture_made: template "artcraftLibrary.pictureMade" = "Picture, {when}";
        /// The mark of a picture in the WebP format, which has no small version.
        webp: "artcraftLibrary.webp" = "WebP";

        place: "artcraftLibrary.place" = "Place";
        open_document: "artcraftLibrary.openDocument" = "Open a document first.";
        downloading: "artcraftLibrary.downloading" = "Downloading...";
        placed: "artcraftLibrary.placed" = "Picture placed.";
        document_changed: "artcraftLibrary.documentChanged" = "The document changed before the picture arrived. Press Place again.";
        gone: "artcraftLibrary.gone" = "This picture is no longer available.";
        too_large: "artcraftLibrary.tooLarge" = "This picture is too large to place from here. Download it from the website and use File > Place.";
        unreadable: "artcraftLibrary.unreadable" = "This picture could not be read.";
        not_downloaded: "artcraftLibrary.notDownloaded" = "The picture could not be downloaded.";
        open_library: "artcraftLibrary.openLibrary" = "Open Library on Website";
    }
}
