//! Built-in words of the choice family.

craft_ui::words! {
    /// The words of the rating's stars.
    pub struct ChoiceWords {
        unrated: "choice.ratingUnrated" = "Unrated";
        swatch_mixed: "choice.swatchMixed" = "Mixed";
        swatch_none: "choice.swatchNone" = "None";
        swatch_empty: "choice.swatchEmpty" = "Empty";
        show_all: "choice.showAll" = "Show all";
        inverted: "choice.inverted" = "Inverted";
        swatch_split: template "choice.swatchSplit" = "{before} / {after}";
        modified: template "choice.modified" = "{name}, modified";
        stars: count "choice.ratingStars" = "{n} star" | "{n} stars";
    }
}
