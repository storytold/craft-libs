//! The standalone Wasm test runs this program with no host functions.
//! A distinct exit code identifies each failure even without a console.

use std::process::ExitCode;

use craft_i18n::{DateTime, I18n, Lang, Region, TimeZone};

fn main() -> ExitCode {
    // Offer another language so English is a fallback, not the only choice.
    let (i18n, problems) = I18n::new(&[("fr", "", "")], &["fr"]);
    if !problems.is_empty() || i18n.match_tag("fr").is_none_or(|lang| lang == Lang::EN) {
        return ExitCode::from(1);
    }
    if i18n.system_lang() != Lang::EN {
        return ExitCode::from(2);
    }
    if Region::system() != Region::from_tag("") {
        return ExitCode::from(3);
    }
    // Compare both winter and summer to catch a seasonal offset.
    for unix in [1_704_067_200, 1_719_792_000] {
        if DateTime::from_unix(unix, TimeZone::Local) != DateTime::from_unix(unix, TimeZone::Utc) {
            return ExitCode::from(4);
        }
    }
    ExitCode::SUCCESS
}
