//! Generic repeated-word and spacing checks, shared with the other languages proofed by their
//! script, with Gujarati messages. No Gujarati-specific grammar or case rules are inferred.

use crate::script_checks::Rules;
use crate::{Issue, ProofLang};

/// Checks `text` for repeated words, spacing problems and vowel letters typed in parts
/// (`અ` + `ા` for `આ`), with Gujarati messages.
pub fn check(text: &str) -> Vec<Issue> {
    crate::script_checks::check(text, &RULES)
}

const RULES: Rules = Rules {
    lang: ProofLang::Gu,
    script: &super::SCRIPT,
    in_parts: Some(&crate::vowel_letters::InParts {
        sequences: crate::vowel_letters::GUJARATI, message: "સ્વર ભાગોમાં લખાયો છે"
    }),
    repeated_word: "પુનરાવર્તિત શબ્દ",
    space_before_punctuation: "વિરામચિહ્ન પહેલાં જગ્યા",
    double_space: "બેવડી જગ્યા",
    flag_repeat,
};

/// Gujarati doubles words on purpose all the time (`ધીરે ધીરે`, `ઘર ઘર`, `નાના નાના`, `ના ના`),
/// so a doubled Gujarati word is flagged only when it is one of these postpositions, auxiliaries
/// and conjunctions, which are never doubled on purpose (`છે છે`, `અને અને`). A doubled word in
/// another script is flagged as in the other languages.
const NEVER_DOUBLED: &[&str] = &[
    "નો",
    "ની",
    "નું",
    "નાં",
    "માં",
    "થી",
    "ને",
    "પર",
    "સુધી",
    "માટે",
    "છે",
    "છો",
    "છીએ",
    "છું",
    "હતો",
    "હતી",
    "હતું",
    "હતા",
    "અને",
    "કે",
    "અથવા",
    "તથા",
    "પણ",
    "પરંતુ",
    "કિંતુ",
    "કિન્તુ",
];

fn flag_repeat(w: &str) -> bool {
    !w.chars().any(super::is_gujarati_char) || NEVER_DOUBLED.contains(&w)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::IssueKind;

    #[test]
    fn intentional_repeats_are_fine() {
        for text in [
            "હા હા, હું આવીશ.",
            "ના ના, આ નથી.",
            "ધીમે ધીમે ચાલ.",
            "સાચે સાચે બોલ.",
            "ઘર ઘર દીવા થયા.",
            "બધે બધે ફર્યો.",
            "નાના નાના બાળકો",
            "ધીરે ધીરે ચાલો.",
            "જુદા જુદા રંગ",
            "કોઈ કોઈ વાર",
        ] {
            assert!(check(text).is_empty(), "{text}: {:?}", check(text));
        }
        for text in ["આ સાચું છે છે.", "રામ અને અને સીતા", "ઘર માં માં ગયો."] {
            assert_eq!(check(text).len(), 1, "{text}");
        }
        assert!(check("1 1").is_empty());
        assert!(check("૧ ૧").is_empty());
    }

    #[test]
    fn repeated_words_and_spaces_have_gujarati_messages() {
        let text = "આ ઘર છે છે ,  શાળા.";
        let issues = check(text);
        assert_eq!(issues.len(), 3, "{issues:?}");
        assert_eq!(issues[0].message, "પુનરાવર્તિત શબ્દ: “છે”");
        assert_eq!(issues[0].suggestions, ["છે"]);
        assert_eq!(&text[issues[0].start..issues[0].end], "છે છે");
        assert!(issues.iter().any(|i| i.message == "વિરામચિહ્ન પહેલાં જગ્યા" && &text[i.start..i.end] == " ,"));
        assert!(issues.iter().any(|i| i.message == "બેવડી જગ્યા"));
        assert!(issues.iter().all(|i| i.lang == ProofLang::Gu && i.kind == IssueKind::Grammar));
        // Latin words doubled inside Gujarati text are still flagged.
        assert_eq!(check("આ the the છે").len(), 1);
    }

    #[test]
    fn ratios_and_scores_keep_their_spaces() {
        for text in ["3 : 1", "1 : 2", "સ્કોર 12 : 10.", "૩ : ૧", "૧ : ૨", "સ્કોર ૧૨ : ૧૦."] {
            assert!(check(text).is_empty(), "{text}: {:?}", check(text));
        }
        for text in ["શબ્દ : બીજો", "3 : શબ્દ", "3 :", "૩ : શબ્દ", "૩ :"] {
            assert!(check(text).iter().any(|i| i.message == "વિરામચિહ્ન પહેલાં જગ્યા"), "{text}");
        }
    }

    proptest::proptest! {
        #[test]
        fn never_panics_and_ranges_are_valid(s in "\\PC{0,80}") {
            for issue in check(&s) {
                proptest::prop_assert!(issue.start <= issue.end && issue.end <= s.len());
                proptest::prop_assert!(s.is_char_boundary(issue.start) && s.is_char_boundary(issue.end));
            }
        }
    }
}
