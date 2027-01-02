//! An app's own choice over the suite's: its fields win, the rest follow the suite, and the component set is always
//! the app's.

use craft_theme::{AppDefaults, ComponentSet, ModeChoice, Size, SuiteChoice, ThemeId, ThemePair};

#[test]
fn an_apps_own_fields_win_the_rest_follow_the_suite_and_the_set_stays_the_apps() {
    let defaults = AppDefaults {
        theme: ThemePair::same(ThemeId::suite_default()),
        mode: ModeChoice::Light,
        size: Size::Comfortable,
        sizes: Default::default(),
        set: ComponentSet::Productivity,
    };
    let graphite = ThemeId::parse("craft.graphite").expect("id");
    let studio = ThemeId::parse("craft.studio").expect("id");
    let suite =
        SuiteChoice { theme_light: Some(graphite.clone()), theme_dark: Some(graphite.clone()), size: Some(Size::Compact), ..SuiteChoice::default() };
    assert_eq!(suite.with_app(&SuiteChoice::default()), suite, "an app with nothing chosen shows the suite's choice");
    let own = SuiteChoice { theme_dark: Some(studio.clone()), mode: Some(ModeChoice::Dark), ..SuiteChoice::default() };
    let shown = suite.with_app(&own).with_defaults(&defaults);
    assert_eq!((shown.theme.light, shown.theme.dark, shown.mode, shown.size), (graphite, studio, ModeChoice::Dark, Size::Compact));
    assert_eq!(shown.set, ComponentSet::Productivity, "no stored choice carries a component set");
}
