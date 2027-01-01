//! The separator rule of every blend mode list, and the icons its entries carry.

use craft_behavior::IconId;
use craft_ui::patterns::blend_keys::{BlendKeyEntry, BlendShortcut, blend_entries};
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::env::Label;
use craft_ui::testing::trial;

/// The positions of the separators in the entries `modes` give.
fn separators(modes: &[BlendKeyEntry<&'static str>]) -> Vec<usize> {
    let entries = blend_entries(modes, |mode| Label::from(mode.key));
    entries.iter().enumerate().filter(|(_, entry)| entry.is_separator()).map(|(at, _)| at).collect()
}

#[trial]
fn separators_head_photoshops_groups_and_never_lead() {
    use BlendShortcut as S;
    let lettered = |key, shortcut| BlendKeyEntry::new(key, shortcut);

    // A list that starts with a group head has no leading separator.
    assert_eq!(separators(&[lettered("darken", S::Darken), lettered("multiply", S::Multiply), lettered("lighten", S::Lighten)]), vec![2]);
    // Pass Through and Normal are in the first group.
    assert_eq!(separators(&[lettered("passThrough", S::PassThrough), lettered("normal", S::Normal), lettered("darken", S::Darken)]), vec![2]);
    // Behind and Clear stay in the first group.
    assert_eq!(
        separators(&[lettered("normal", S::Normal), lettered("behind", S::Behind), lettered("clear", S::Clear), lettered("darken", S::Darken)]),
        vec![3]
    );
    // An unlettered mode never heads a group, first or not.
    assert_eq!(
        separators(&[
            lettered("multiply", S::Multiply),
            BlendKeyEntry::unlettered("darkerColor"),
            lettered("lighten", S::Lighten),
            lettered("overlay", S::Overlay)
        ]),
        vec![2, 4]
    );
    assert!(separators(&[BlendKeyEntry::unlettered("darkerColor"), lettered("multiply", S::Multiply)]).is_empty());
}

#[trial]
fn a_marked_entry_heads_a_group_with_or_without_a_letter() {
    use BlendShortcut as S;
    let lettered = |key, shortcut| BlendKeyEntry::new(key, shortcut);

    // Apply Image's Blending: Add and Subtract (no letters) are a group of their own between Hard Mix and Difference.
    assert_eq!(
        separators(&[
            lettered("hardMix", S::HardMix),
            BlendKeyEntry::unlettered("add").heads_group(),
            BlendKeyEntry::unlettered("subtract"),
            lettered("difference", S::Difference),
        ]),
        vec![1, 4]
    );
    // A lettered mode that is not a head of the layer menu can be marked too.
    assert_eq!(separators(&[lettered("normal", S::Normal), lettered("multiply", S::Multiply).heads_group()]), vec![1]);
    // Marking a mode that already heads a group gives one separator, not two.
    assert_eq!(separators(&[lettered("normal", S::Normal), lettered("darken", S::Darken).heads_group()]), vec![1]);
    // A marked first entry still has no separator above it.
    assert!(separators(&[BlendKeyEntry::unlettered("add").heads_group(), BlendKeyEntry::unlettered("subtract")]).is_empty());
}

/// An entry given an icon shows it before its label in the list, as every blend list builds its entries here (the
/// Layers panel, tool modes, parameter dialogs such as Fill and Fade, Layer Style); an entry without one shows none,
/// and the icons change neither the groups nor the labels (photocraft#18374).
#[trial]
fn an_entry_icon_shows_in_the_list_and_leaves_the_groups() {
    use BlendShortcut as S;
    let darken = IconId::new("blend_darken");
    let lighten = IconId::new("blend_lighten");
    let modes = [
        BlendKeyEntry::new("normal", S::Normal),
        BlendKeyEntry::new("darken", S::Darken).icon(darken.clone()),
        BlendKeyEntry::new("multiply", S::Multiply).icon(darken.clone()),
        BlendKeyEntry::new("lighten", S::Lighten).icon(lighten.clone()),
        BlendKeyEntry::unlettered("add").heads_group().icon(lighten.clone()),
    ];
    let entries = blend_entries(&modes, |mode| Label::from(mode.key));
    let icon_of = |key: &str| {
        let entry = entries.iter().find(|entry| entry.value().is_some_and(|value| *value == key)).unwrap_or_else(|| panic!("no {key} entry"));
        assert_eq!(entry.label().as_str(), key, "the icon leaves the label");
        entry.icon_spec().cloned()
    };
    assert_eq!(icon_of("normal"), None, "an entry without an icon shows none");
    assert_eq!(icon_of("darken"), Some(IconSpec::svg(darken.clone())));
    assert_eq!(icon_of("multiply"), Some(IconSpec::svg(darken)), "every mode of a group carries its icon");
    assert_eq!(icon_of("lighten"), Some(IconSpec::svg(lighten.clone())));
    assert_eq!(icon_of("add"), Some(IconSpec::svg(lighten)), "an unlettered mode carries its icon too");
    assert!(entries.iter().filter(|entry| entry.is_separator()).all(|entry| entry.icon_spec().is_none()), "a separator has no icon");
    assert_eq!(separators(&modes), vec![1, 4, 6], "the icons leave the groups as they are");
}
