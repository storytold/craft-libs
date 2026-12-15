use super::{ControlOptions, EnvNames, OptionsError, Source, Sources};
use craft_ui::testing::trial;

/// A malformed environment port is reported, while an explicit flag avoids reading it.
#[trial]
fn a_bad_port_variable_is_an_error_and_a_flag_wins_over_it() {
    let names = EnvNames::for_app("CRAFTAPP");
    for bad in ["abc", "70000", "-1", "98 76", "9876x"] {
        let lookup = |name: &str| (name == names.port).then(|| bad.into());
        assert!(matches!(ControlOptions::resolve_with(ControlOptions::default(), &names, true, lookup),
            Err(OptionsError::NotAPort { value, shown }) if value == bad && shown == names.port));
        let flags =
            ControlOptions { port: Some(9), sources: Sources { port: Some(Source::Flag), ..Sources::default() }, ..ControlOptions::default() };
        let resolved = ControlOptions::resolve_with(flags, &names, true, lookup);
        assert!(matches!(resolved, Ok(ControlOptions { port: Some(9), sources: Sources { port: Some(Source::Flag), .. }, .. })));
    }
    let blank = ControlOptions::resolve_with(ControlOptions::default(), &names, true, |name| (name == names.port).then(|| "  ".into()));
    assert!(matches!(blank, Ok(ControlOptions { port: None, .. })));
}
