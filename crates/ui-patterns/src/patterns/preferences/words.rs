//! Built-in words of the preferences family.

craft_ui::words! {
    /// The words of the preferences window: its title, search, page list or cards and buttons that are not shared words. OK and
    /// Cancel are `CommonWords`.
    pub struct PreferencesWords {
        title: "preferences.title" = "Preferences";
        search_label: "preferences.searchLabel" = "Search settings";
        search_placeholder: "preferences.searchPlaceholder" = "Search";
        title_search_placeholder: "preferences.titleSearchPlaceholder" = "Search Preferences";
        clear_search: "preferences.clearSearch" = "Clear search";
        pages_label: "preferences.pagesLabel" = "Pages";
        cards_label: "preferences.cardsLabel" = "Settings";
        match_one: template "preferences.matchOne" = "{n} match";
        match_other: template "preferences.matchOther" = "{n} matches";
        no_matches: "preferences.noMatches" = "No matching settings";
        suggestions_label: "preferences.suggestionsLabel" = "Suggested settings";
        see_all: template "preferences.seeAll" = "{text} - see all results";
        no_results: template "preferences.noResults" = "No results found for \"{text}\"";
        results_for: template "preferences.resultsFor" = "Results for \"{text}\"";
        page_shown: template "preferences.pageShown" = "{setting}: {page} page";
        empty_page: "preferences.emptyPage" = "These settings aren't available yet.";
        apply: "preferences.apply" = "Apply";
        help: "preferences.help" = "Help";
        previous: "preferences.previous" = "Previous";
        prev: "preferences.prev" = "Prev";
        next: "preferences.next" = "Next";
        reset_section: "preferences.resetSection" = "Reset Section";
        reset_page: "preferences.resetPage" = "Reset…";
        hex_label: "preferences.hexLabel" = "Hex color";
        default_hint: "preferences.defaultHint" = "Default";
        cannot_ok: "preferences.cannotOk" = "These settings can't be applied yet.";
    }
}

craft_ui::words! {
    pub(crate) struct PreferencesCaptionWords {
        label: "preferences.captionLabel" = "Setting description";
    }
}

craft_ui::words! {
    /// The words of a settings document: the note under a setting read at launch and the refusal of Apply.
    /// `{error}` is why Apply refused the values.
    pub struct SettingsDocumentWords {
        restart: "settingsDocument.restart" = "Applies at next launch.";
        invalid: template "settingsDocument.invalid" = "These settings can't be applied: {error}";
    }
}
