use super::*;

fn nb() -> ProofLang {
    ProofLang::from_tag(Some("nb-NO"))
}

fn nn() -> ProofLang {
    ProofLang::from_tag(Some("nn-NO"))
}

/// Each issue as the text it covers and its first suggestion.
fn marks(text: &str, lang: ProofLang) -> Vec<(String, String)> {
    check_in(text, lang, false)
        .into_iter()
        .map(|i| (text.get(i.start..i.end).unwrap().to_string(), i.suggestions.first().cloned().unwrap_or_default()))
        .collect()
}

/// Is `covered` marked in `text`, with `fix` as the first suggestion?
fn fixes(text: &str, lang: ProofLang, covered: &str, fix: &str) -> bool {
    marks(text, lang).iter().any(|(c, f)| c == covered && f == fix)
}

/// `text` with each issue's first suggestion put in, from the last issue to the first.
fn corrected(text: &str, lang: ProofLang) -> String {
    let mut issues = check_in(text, lang, false);
    issues.sort_by_key(|i| std::cmp::Reverse(i.start));
    let mut out = text.to_string();
    for i in issues {
        out.replace_range(i.start..i.end, i.suggestions.first().map_or("", String::as_str));
    }
    out
}

#[track_caller]
fn quiet(text: &str, lang: ProofLang) {
    assert!(marks(text, lang).is_empty(), "{text:?}: {:?}", marks(text, lang));
}

#[test]
fn days_months_and_currencies_are_lower_case_mid_sentence() {
    for (text, covered) in [
        ("Vi ses på Mandag.", "Mandag"),
        ("Hun reiser i Januar til Bergen.", "Januar"),
        ("Møtet er flyttet til Fredagen etter.", "Fredagen"),
        ("Det kostet 200 Kroner.", "Kroner"),
        ("Han kommer 3. Mai i år.", "Mai"),
    ] {
        assert!(fixes(text, nb(), covered, &covered.to_lowercase()), "{text}: {:?}", marks(text, nb()));
    }
    assert!(fixes("Me ses på Laurdag.", nn(), "Laurdag", "laurdag"));
    for text in [
        "Mandag er det fri.",
        "Det var i går. Fredag kommer snart.",
        "Planen: Tirsdag møte, onsdag fri.",
        "Han sa «Søndag» med trykk.",
        "VI SES PÅ MANDAG.",
        "Hun heter Mai og bor i Oslo.",
        "Vi leser August Strindberg.",
        "Romsonden landet på Mars i fjor.",
        "Han så Euro 2024 på TV.",
        "Prisen er i Kroner, sa han.",
    ] {
        quiet(text, nb());
    }
}

#[test]
fn the_day_of_a_date_takes_a_period() {
    assert!(fixes("Vi feirer 17 mai i sentrum.", nb(), "17 mai", "17. mai"));
    assert!(fixes("Frist (1 juni) gjeld.", nn(), "1 juni", "1. juni"));
    for text in ["Vi feirer 17. mai i sentrum.", "Det var 320 mai-blomster.", "Han ble 32 mai-dager eldre.", "Versjon 2.17 mai komme."] {
        quiet(text, nb());
    }
}

#[test]
fn fixed_expressions_written_together_or_apart() {
    assert!(fixes("Vi drar idag.", nb(), "idag", "i dag"));
    assert!(fixes("Idag drar vi.", nb(), "Idag", "I dag"));
    assert!(fixes("Prøv påny senere.", nb(), "påny", "på ny"));
    assert!(fixes("Jeg har ingenting i mot det.", nb(), "i mot", "imot"));
    assert!(fixes("Kom til bake snart.", nn(), "til bake", "tilbake"));
    // Each variety writes `etter hvert` its own way.
    assert!(fixes("Det kommer etterhvert.", nb(), "etterhvert", "etter hvert"));
    assert!(fixes("Det kjem etterhvert.", nn(), "etterhvert", "etter kvart"));
    assert!(fixes("Vi ses imorgen.", nb(), "imorgen", "i morgen"));
    assert!(fixes("Vi sest imorgon.", nn(), "imorgon", "i morgon"));
    for text in ["Vi drar i dag.", "Jeg har ingenting imot det.", "Arbeidet ble igangsatt i fjor.", "Han gikk i motvind."] {
        quiet(text, nb());
    }
}

#[test]
fn abbreviations_keep_their_standard_form() {
    assert!(fixes("Ta med frukt, f. eks. epler.", nb(), "f. eks.", "f.eks."));
    assert!(fixes("Det gjelder alle, d.v.s. hele klassen.", nb(), "d.v.s.", "dvs."));
    assert!(fixes("Ta med frukt, t. d. eple.", nn(), "t. d.", "t.d."));
    // `f.eks.` is Bokmål: Nynorsk writes `t.d.`, and leaves the Bokmål forms to the spelling check.
    assert!(!marks("Ta med frukt, f. eks. eple.", nn()).iter().any(|(_, f)| f == "f.eks."));
    assert!(fixes("Vi har stengt pga. av været.", nb(), "pga. av", "pga."));
    assert!(fixes("Vi har stengt pga av været.", nn(), "pga av", "pga."));
    assert!(fixes("Han svarte mht. til saken.", nb(), "mht. til", "mht."));
    for text in ["Ta med frukt, f.eks. epler.", "Vi har stengt pga. avtalen.", "Det gjelder alle, dvs. hele klassen.", "Se www.f.eks.no for mer."] {
        quiet(text, nb());
    }
}

#[test]
fn the_genitive_has_no_apostrophe_except_after_s_x_z() {
    assert!(fixes("Dette er Ola's bil.", nb(), "Ola's", "Olas"));
    assert!(fixes("Dette er Kari’s bok.", nn(), "Kari’s", "Karis"));
    assert!(fixes("Vi leste Hans's brev.", nb(), "Hans's", "Hans'"));
    for text in ["Dette er Olas bil.", "Vi leste Hans' brev.", "Vi spiste på McDonald's.", "Sangen heter «it's late».", "Se NRK's sending."] {
        quiet(text, nb());
    }
}

#[test]
fn og_joins_two_verbs_in_the_same_form() {
    assert!(fixes("De sitter å prater om været.", nb(), "å", "og"));
    assert!(fixes("Han går å tenker på det.", nb(), "å", "og"));
    assert!(fixes("Dei sit å snakkar om vêret.", nn(), "å", "og"));
    for text in ["De sitter og prater om været.", "Hun begynte å lese.", "Han gikk for å handle.", "De går å heller lete i morgen."] {
        quiet(text, nb());
    }
}

#[test]
fn a_pronoun_ending_a_prepositional_phrase_takes_the_object_form() {
    assert!(fixes("Han bor sammen med de.", nb(), "de", "dem"));
    assert!(fixes("Pakken ligger hos jeg, ikke deg.", nb(), "jeg", "meg"));
    assert!(fixes("Vi snakket med De.", nb(), "De", "Dem"));
    for text in ["Han bor sammen med de andre.", "Vi er på du.", "Hun snakket med han.", "Fra du var liten, har du lest."] {
        quiet(text, nb());
    }
    // Nynorsk's own pronoun: `de` (you-all, subject) takes `dykk`.
    assert!(fixes("Han bur saman med de.", nn(), "de", "dykk"));
    // Nynorsk writes `ho` as the object too.
    quiet("Pakken ligg med ho, ikkje deg.", nn());
    // Nynorsk's own spellings of `uten`/`fra` are prepositions too.
    assert!(fixes("Ho dreg utan de.", nn(), "de", "dykk"));
    assert!(fixes("Pakken kom frå de.", nn(), "de", "dykk"));
    for text in ["Han bur saman med dykk.", "Han bur saman med han.", "Vi er på du.", "Han bur saman med dei."] {
        quiet(text, nn());
    }
}

#[test]
fn spacing_around_punctuation() {
    assert!(fixes("Vi kjøper brød , melk og egg.", nb(), " ,", ","));
    assert!(fixes("Turen ( kun ansatte) er flyttet.", nb(), "( ", "("));
    assert!(fixes("Turen (kun ansatte ) er flyttet.", nb(), " )", ")"));
    assert!(fixes("Køen var  lang.", nb(), "  ", " "));
    for text in ["Kampen endte 3 : 1.", "Det gikk fint ;)", "Les mer på nrk .no", "Turen (kun ansatte) er flyttet."] {
        quiet(text, nb());
    }
}

#[test]
fn repeated_words_except_the_ones_norwegian_repeats() {
    assert!(fixes("Det er er feil.", nb(), "er er", "er"));
    for text in ["Ja ja, vi får se.", "Det det handler om, er tid.", "Vi var der der det skjedde.", "De bodde på Bora Bora."] {
        quiet(text, nb());
    }
}

#[test]
fn a_comma_goes_before_men() {
    assert!(fixes("Han kom men ble ikke lenge.", nb(), "kom", "kom,"));
    assert!(fixes("Ho kom men vart ikkje lenge.", nn(), "kom", "kom,"));
    // Språkrådet: always a comma before `men`, `ikke bare …, men også …` too.
    assert!(fixes("Hun var ikke bare snill men også klok.", nb(), "snill", "snill,"));
    for text in ["Han kom, men ble ikke lenge.", "Men hva skjer nå?", "Han fikk et varig men av ulykken."] {
        quiet(text, nb());
    }
}

#[test]
fn a_doubled_auxiliary_around_its_subject_is_removed() {
    assert_eq!(corrected("I dag har jeg har vært der.", nb()), "I dag har jeg vært der.");
    // The subject doubled too: both words go, not the verb alone (`Ho skulle ho koma`).
    assert_eq!(corrected("Ho skulle ho skulle koma.", nn()), "Ho skulle koma.");
    for text in ["I dag har jeg vært der.", "Han sa han skulle komme.", "Har du vært der?", "Skal vi dra nå?"] {
        quiet(text, nb());
    }
    // Two strings built to prove each guard on its own, not real prose: the same auxiliary around
    // a non-pronoun word (the subject-pronoun guard matters, not just "same word twice two
    // apart"), and a repeated non-auxiliary word around a pronoun (the auxiliary-only guard
    // matters too).
    quiet("Har dette har jeg sagt.", nb());
    quiet("Boken han boken leste var tjukk.", nb());
}

#[test]
fn sentences_start_with_a_capital_after_their_end() {
    assert!(fixes("Jeg kom hjem. han var borte.", nb(), "han", "Han"));
    assert!(fixes("Er du der? me ventar.", nn(), "me", "Me"));
    for text in [
        "Ta med frukt, f.eks. epler.",
        "Vi møtes kl. åtte i morgen.",
        "Han kom 17. mai og dro igjen.",
        "Det gjelder bl.a. skolen.",
        "– Kommer du? spurte hun.",
        "«Kommer du?» spurte hun.",
        "Vent… hva var det?",
    ] {
        quiet(text, nb());
    }
}

#[test]
fn messages_follow_the_variety_and_issues_keep_their_language() {
    let text = "Det er er feil på Mandag.";
    let (b, n) = (check_in(text, nb(), false), check_in(text, nn(), false));
    assert_eq!(b.iter().map(|i| (i.start, i.end)).collect::<Vec<_>>(), n.iter().map(|i| (i.start, i.end)).collect::<Vec<_>>());
    assert!(b.iter().zip(&n).any(|(x, y)| x.message != y.message), "Nynorsk text gets Nynorsk messages");
    assert!(b.iter().all(|i| i.lang == nb()) && n.iter().all(|i| i.lang == nn()));
    assert!(check_in(text, ProofLang::from_tag(Some("sv-SE")), false).is_empty());
}

#[test]
fn older_norwegian_tags_reach_the_norwegian_rules() {
    assert_eq!(ProofLang::from_tag(Some("no-NO")), nb());
    assert_eq!(ProofLang::from_tag(Some("nob_NO.UTF-8")), nb());
    assert_eq!(ProofLang::from_tag(Some("nno-NO")), nn());
    assert!(!crate::check_grammar_in("Vi ses på Mandag.", ProofLang::from_tag(Some("no"))).is_empty());
}

/// Each særskriving issue as the text it covers and its first suggestion, against the test
/// dictionary.
fn joined(text: &str, lang: ProofLang) -> Vec<(String, String)> {
    let d = super::test_dict::dictionary();
    check_in_with(text, lang, &d, false)
        .into_iter()
        .map(|i| (text.get(i.start..i.end).unwrap().to_string(), i.suggestions.first().cloned().unwrap_or_default()))
        .collect()
}

#[test]
fn a_compound_the_dictionary_lists_is_written_as_one_word() {
    for (text, covered, fix) in [
        ("Vi spilte fot ball i går.", "fot ball", "fotball"),
        ("Han kjøpte to data maskiner.", "data maskiner", "datamaskiner"),
        // `barne` is no word alone: only a part of compounds.
        ("Barna går i barne hage.", "barne hage", "barnehage"),
        ("Fot ball er gøy.", "Fot ball", "Fotball"),
    ] {
        let found = joined(text, nb());
        assert!(found.iter().any(|(c, f)| c == covered && f == fix), "{text}: {found:?}");
    }
    assert!(joined("Me spelte fot ball.", nn()).iter().any(|(_, f)| f == "fotball"));
}

#[test]
fn særskriving_stays_quiet_where_two_words_are_a_phrase() {
    for text in [
        // Only a compound the dictionary builds from parts, never one it lists.
        "Han bar en fot sekk.",
        // An adjective and a noun, a function word, an infinitive after a modal verb.
        "Han er en stor mann.",
        "Har du fri tid nå?",
        "Det var en gang en konge.",
        "Vi skal lese bok i kveld.",
        // A name mid-sentence, and a misspelled second word.
        "Vi så Fot ball i går.",
        "Vi spilte fot balll i går.",
    ] {
        let d = super::test_dict::dictionary();
        let split: Vec<Issue> = check_in_with(text, nb(), &d, false).into_iter().filter(|i| i.message.starts_with("Sammensatt")).collect();
        assert!(split.is_empty(), "{text}: {split:?}");
    }
    // Without a dictionary the rule is off.
    assert!(check_in_with("Vi spilte fot ball i går.", nb(), &AffixDict::default(), false).is_empty());
}

/// Each `å`/`og` issue (the ones whose fix is `å`, `og` or an infinitive) as the text it covers
/// and its fix, against the test dictionary.
fn aa_og(text: &str, lang: ProofLang) -> Vec<(String, String)> {
    let d = super::test_dict::dictionary();
    check_in_with(text, lang, &d, false)
        .into_iter()
        .filter(|i| i.message.contains("«å»") || i.message.contains("«og»"))
        .map(|i| (text.get(i.start..i.end).unwrap().to_string(), i.suggestions.first().cloned().unwrap_or_default()))
        .collect()
}

#[test]
fn an_infinitive_takes_aa_not_og() {
    for (text, lang) in
        [("Jeg liker og danse.", nb()), ("Desserten er lett og lage.", nb()), ("De gikk dit for og se.", nb()), ("Eg likar og dansa.", nn())]
    {
        assert_eq!(aa_og(text, lang), [("og".to_string(), "å".to_string())], "{text}");
    }
    // The form alone is enough without a dictionary.
    let text = "Jeg liker og danse.";
    let bare = check_in_with(text, nb(), &AffixDict::default(), false);
    assert!(bare.iter().any(|i| text.get(i.start..i.end) == Some("og") && i.suggestions.first().map(String::as_str) == Some("å")), "{bare:?}");
    for text in ["Han prøver og feiler.", "Jeg liker og hater det.", "Vi stemte for og imot.", "Jeg liker kaffe og te."] {
        assert!(aa_og(text, nb()).is_empty(), "{text}: {:?}", aa_og(text, nb()));
    }
}

#[test]
fn the_verb_after_aa_is_an_infinitive() {
    for (text, lang, covered, fix) in [
        ("Hun begynte å leser boka.", nb(), "leser", "lese"),
        ("Bruk tid på å tenkte.", nb(), "tenkte", "tenke"),
        ("Vi lærte å danset.", nb(), "danset", "danse"),
        ("Ho byrja å snakkar.", nn(), "snakkar", "snakka"),
    ] {
        assert_eq!(aa_og(text, lang), [(covered.to_string(), fix.to_string())], "{text}");
    }
    // After a verb of position the fix is `og`, once.
    assert_eq!(aa_og("De sitter å leser.", nb()), [("å".to_string(), "og".to_string())]);
    for text in ["Hun begynte å lese boka.", "Den lille å renner forbi.", "Han lovte å heller vente."] {
        assert!(aa_og(text, nb()).is_empty(), "{text}: {:?}", aa_og(text, nb()));
    }
    // Without a dictionary the finite form can't be told from other words.
    assert!(check_in_with("Hun begynte å leser boka.", nb(), &AffixDict::default(), false).is_empty());
}

#[test]
fn og_joins_two_names() {
    assert_eq!(aa_og("Jeg traff Petra å Petter i går.", nb()), [("å".to_string(), "og".to_string())]);
    assert!(aa_og("Prøv å Google det.", nb()).is_empty());
}

#[test]
fn a_missing_aa_before_an_infinitive() {
    for (text, lang, covered, fix) in [
        ("Hun foretrekker lese romaner.", nb(), "lese", "å lese"),
        ("Vi begynte danse.", nb(), "danse", "å danse"),
        ("Han pleier skrive om kvelden.", nb(), "skrive", "å skrive"),
        ("Ho likar snakka.", nn(), "snakka", "å snakka"),
    ] {
        let found = aa_og(text, lang);
        assert!(found.iter().any(|(c, f)| c == covered && f == fix), "{text}: {found:?}");
    }
    // Noun objects: `kaffe` has no verb forms, `hage` a plural in `-r` but no past tense.
    // Verbs that take a bare infinitive are no trigger.
    for text in ["Jeg liker kaffe.", "Jeg liker hage.", "Hun kan lese.", "Vi lar dem danse."] {
        assert!(aa_og(text, nb()).is_empty(), "{text}: {:?}", aa_og(text, nb()));
    }
    assert!(check_in_with("Vi begynte danse.", nb(), &AffixDict::default(), false).is_empty());
}

/// Each agreement issue as the text it covers and its suggestions, against the test dictionary.
fn agreement(text: &str, lang: ProofLang) -> Vec<(String, Vec<String>)> {
    let d = super::test_dict::dictionary();
    check_in_with(text, lang, &d, false)
        .into_iter()
        .filter(|i| i.message.contains("kjønn") || i.message.contains("samsvar") || i.message.contains("ubestemt form"))
        .map(|i| (text.get(i.start..i.end).unwrap().to_string(), i.suggestions))
        .collect()
}

#[test]
fn the_indefinite_article_takes_the_gender_of_its_noun() {
    for (text, lang, covered, fix) in [
        ("Vi kjøpte en hus.", nb(), "en hus", "et hus"),
        ("Det er et bil.", nb(), "et bil", "en bil"),
        ("Hun spiste ei eple.", nb(), "ei eple", "et eple"),
        ("En hus ble solgt.", nb(), "En hus", "Et hus"),
        ("Dei kjøpte ein hus.", nn(), "ein hus", "eit hus"),
    ] {
        let found = agreement(text, lang);
        assert!(found.iter().any(|(c, f)| c == covered && f.first().map(String::as_str) == Some(fix)), "{text}: {found:?}");
    }
    // `bil` is masculine: it has no feminine `-a` form, so `ei bil` is wrong in both varieties.
    assert_eq!(agreement("Dei såg eit bil.", nn()), [("eit bil".to_string(), vec!["ein bil".to_string()])]);
    assert_eq!(agreement("Dei såg ei bil.", nn()), [("ei bil".to_string(), vec!["ein bil".to_string()])]);
    assert_eq!(agreement("Hun så ei bil.", nb()), [("ei bil".to_string(), vec!["en bil".to_string()])]);
    // `bok` has `boka`: both `en bok` and `ei bok` stand, and a neuter article is offered both.
    assert_eq!(agreement("Hun leste et bok.", nb()), [("et bok".to_string(), vec!["en bok".to_string(), "ei bok".to_string()])]);
    // A noun of both genders or none, and a present-tense verb after `en` ("one").
    for text in ["Vi kjøpte et hus.", "Det er en bil.", "Det var et bad.", "Det var en bad.", "Som en bor i byen, vet en det."] {
        assert!(agreement(text, nb()).is_empty(), "{text}: {:?}", agreement(text, nb()));
    }
    assert!(check_in_with("Vi kjøpte en hus.", nb(), &AffixDict::default(), false).is_empty());
    // A present-tense verb isn't a noun, even if its "en"/"et" pattern would otherwise match.
    assert!(agreement("Vi så et hopper i hagen.", nb()).is_empty());
    // A function word after the article isn't a noun either.
    assert!(agreement("Det er et flere.", nb()).is_empty());
}

#[test]
fn a_possessive_after_a_definite_noun_agrees_with_it() {
    for (text, covered, fix) in
        [("Jeg lånte bilen ditt.", "ditt", "din"), ("Huset min er stort.", "min", "mitt"), ("Bilene vår er fine.", "vår", "våre")]
    {
        let found = agreement(text, nb());
        assert!(found.iter().any(|(c, f)| c == covered && f.first().map(String::as_str) == Some(fix)), "{text}: {found:?}");
    }
    // Agreeing, and a possessive before another noun, which it belongs to.
    for text in ["Jeg lånte bilen din.", "Huset mitt er stort.", "Han kastet min ball.", "Bilene våre er fine."] {
        assert!(agreement(text, nb()).is_empty(), "{text}: {:?}", agreement(text, nb()));
    }
}

#[test]
fn a_definite_noun_cant_follow_an_indefinite_article() {
    for (text, lang, covered, fix) in [
        ("Vi kjøpte et huset.", nb(), "et huset", "et hus"),
        ("Det er en bilen.", nb(), "en bilen", "en bil"),
        ("Det var et bilen.", nb(), "et bilen", "en bil"),
        ("Dei kjøpte eit huset.", nn(), "eit huset", "eit hus"),
    ] {
        let found = agreement(text, lang);
        assert!(found.iter().any(|(c, f)| c == covered && f.first().map(String::as_str) == Some(fix)), "{text}: {found:?}");
    }
    for text in ["Vi kjøpte et hus.", "Det er en bil.", "Bilen min er ny.", "Vi kjøpte et badet."] {
        assert!(agreement(text, nb()).is_empty(), "{text}: {:?}", agreement(text, nb()));
    }
}

#[test]
fn the_article_and_adjective_agree_with_the_nouns_gender() {
    for (text, lang, covered, fix) in [
        ("Hun kjøpte et ny bil.", nb(), "et ny bil", "en ny bil"),
        ("Jeg så en gammelt hus.", nb(), "en gammelt hus", "et gammelt hus"),
        ("Dette er eit ny bil.", nn(), "eit ny bil", "ein ny bil"),
    ] {
        let found = agreement(text, lang);
        assert!(found.iter().any(|(c, f)| c == covered && f.first().map(String::as_str) == Some(fix)), "{text}: {found:?}");
    }
    for text in ["Hun kjøpte en ny bil.", "Jeg så et gammelt hus.", "Hun er ny her.", "Det var en rolig bil."] {
        assert!(agreement(text, nb()).is_empty(), "{text}: {:?}", agreement(text, nb()));
    }
}

#[test]
fn a_quantifier_agrees_with_its_noun_in_gender_and_number() {
    for (text, lang, covered, fix) in [
        ("Vi har løst hvert problemer.", nb(), "hvert problemer", "hvert problem"),
        ("Hver biler ble solgt.", nb(), "Hver biler", "Hver bil"),
        ("Han leste hvert bil.", nb(), "hvert bil", "hver bil"),
        ("Ho las kvart bil.", nn(), "kvart bil", "kvar bil"),
    ] {
        let found = agreement(text, lang);
        assert!(found.iter().any(|(c, f)| c == covered && f.first().map(String::as_str) == Some(fix)), "{text}: {found:?}");
    }
    for text in
        ["Vi har løst hvert problem.", "Hver bil er fin.", "Hvert hus er stort.", "Hver er fin.", "Vi har hvert flere.", "Hvert hopper er stort."]
    {
        assert!(agreement(text, nb()).is_empty(), "{text}: {:?}", agreement(text, nb()));
    }
}

#[test]
fn a_prenominal_possessive_agrees_with_its_noun() {
    for (text, lang, covered, fix) in [
        ("Hun er kjent for sin romaner.", nb(), "sin", "sine"),
        ("Dei las sitt romaner.", nb(), "sitt", "sine"),
        ("Sin romaner solgte godt.", nb(), "Sin", "Sine"),
    ] {
        let found = agreement(text, lang);
        assert!(found.iter().any(|(c, f)| c == covered && f.first().map(String::as_str) == Some(fix)), "{text}: {found:?}");
    }
    for text in ["Min bil er fin.", "Sitt hus er stort.", "Sine biler er fine.", "Sin er fin.", "Sitt flere er stort.", "Sitt hopper er stort."] {
        assert!(agreement(text, nb()).is_empty(), "{text}: {:?}", agreement(text, nb()));
    }
}

// Regression tests from the review of the PR.

#[test]
fn a_repeated_word_across_a_line_break_is_left_alone() {
    quiet("Navn\nnavn på avsender", nb());
    assert!(fixes("Dette er er bra.", nb(), "er er", "er"));
}

#[test]
fn bokmal_ei_is_not_told_against_a_common_gender_noun() {
    for text in ["Hun leste ei bok.", "Hun leste ei ny bok."] {
        assert!(agreement(text, nb()).is_empty(), "{text}: {:?}", agreement(text, nb()));
    }
    assert!(agreement("Ho las ei ny bok.", nn()).is_empty(), "{:?}", agreement("Ho las ei ny bok.", nn()));
    // A neuter noun still rejects it, and so does the neuter article against a common one.
    assert!(!agreement("Hun spiste ei eple.", nb()).is_empty());
}

#[test]
fn ei_stands_when_the_dictionary_records_no_feminine_forms() {
    // `bok` and `boken` without `boka`: such a dictionary can't show that `ei` is wrong.
    let d = super::test_dict::dictionary_without(&["boka"]);
    let told = |text: &str| check_in_with(text, nb(), &d, false).into_iter().filter(|i| i.message.contains("kjønn")).count();
    assert_eq!(told("Hun leste ei bok."), 0);
    assert_eq!(told("Hun leste ei ny bok."), 0);
    assert!(told("Hun spiste ei eple.") > 0);
}

#[test]
fn a_possessive_before_a_noun_with_one_form_for_singular_and_plural_is_left_alone() {
    assert!(agreement("De solgte sine hus.", nb()).is_empty());
    let found = agreement("Hun er kjent for sin romaner.", nb());
    assert!(found.iter().any(|(c, f)| c == "sin" && f.first().map(String::as_str) == Some("sine")), "{found:?}");
}

#[test]
fn a_definite_noun_in_e_is_recovered_after_an_indefinite_article() {
    let found = agreement("Hun spiste et eplet.", nb());
    assert!(found.iter().any(|(c, f)| c == "et eplet" && f.first().map(String::as_str) == Some("et eple")), "{found:?}");
    assert!(!agreement("Vi kjøpte et huset.", nb()).is_empty());
}

#[test]
fn a_past_tense_after_an_article_is_not_a_definite_noun() {
    for text in ["Hvis en kastet ballen, kunne de se det.", "Et kastet anker sank."] {
        assert!(agreement(text, nb()).is_empty(), "{text}: {:?}", agreement(text, nb()));
    }
}

#[test]
fn og_is_only_offered_for_a_present_tense_after_a_present_verb_of_position() {
    assert!(aa_og("Han gikk å tenker på det.", nb()).is_empty(), "{:?}", aa_og("Han gikk å tenker på det.", nb()));
    assert_eq!(aa_og("Han går å tenker på det.", nb()), [("å".to_string(), "og".to_string())]);
}

#[test]
fn og_between_two_past_tense_verbs_is_left_alone() {
    for (text, lang) in [("Hun prøvde og greide det.", nb()), ("Ho prøvde og dansa.", nn())] {
        assert!(aa_og(text, lang).is_empty(), "{text}: {:?}", aa_og(text, lang));
    }
    assert_eq!(aa_og("Jeg liker og danse.", nb()), [("og".to_string(), "å".to_string())]);
    assert_eq!(aa_og("De gikk dit for og se.", nb()), [("og".to_string(), "å".to_string())]);
    assert_eq!(aa_og("Eg likar og dansa.", nn()), [("og".to_string(), "å".to_string())]);
}

#[test]
fn a_noun_object_after_a_finite_verb_does_not_hide_the_infinitive_fix() {
    assert_eq!(aa_og("Hun begynte å selger kaffe.", nb()), [("selger".to_string(), "selge".to_string())]);
    assert!(aa_og("Hun begynte å raskt lese.", nb()).is_empty());
}

#[test]
fn a_neuter_noun_with_an_et_definite_is_no_verb_after_a_trigger() {
    assert!(aa_og("Jeg liker eple.", nb()).is_empty(), "{:?}", aa_og("Jeg liker eple.", nb()));
    assert!(aa_og("Hun foretrekker lese romaner.", nb()).iter().any(|(c, _)| c == "lese"));
}

#[test]
fn men_as_a_noun_after_an_adjective_or_preposition_takes_no_comma() {
    quiet("Han slapp fra ulykken uten varige men.", nb());
    assert!(fixes("Han kom men ble ikke lenge.", nb(), "kom", "kom,"));
}

#[test]
fn nynorsk_ho_is_a_valid_object_form() {
    quiet("Pakken kom frå ho.", nn());
    assert!(fixes("Pakken kom frå de.", nn(), "de", "dykk"));
}

#[test]
fn a_doubled_auxiliary_in_a_cleft_is_left_alone() {
    quiet("Jeg vet hva det er du er redd for.", nb());
    assert!(fixes("I dag har jeg har vært der.", nb(), " har", ""));
}

#[test]
fn the_first_word_takes_a_capital_only_when_asked() {
    let first = |text: &str, capital_first: bool| {
        check_in_with(text, nb(), &AffixDict::default(), capital_first).into_iter().any(|i| i.message.starts_with("Stor forbokstav") && i.start == 0)
    };
    assert!(first("hei der.", true));
    assert!(!first("hei der.", false));
    assert!(!first("Hei der.", true));
    assert!(!first("iPhone er bra.", true));
}

#[test]
fn a_quantifier_or_possessive_before_a_plural_in_e_is_corrected() {
    let found = agreement("Hvert hager ble solgt.", nb());
    assert!(found.iter().any(|(c, f)| c == "Hvert hager" && f.first().map(String::as_str) == Some("Hver hage")), "{found:?}");
    let found = agreement("Mitt hager ble solgt.", nb());
    assert!(found.iter().any(|(c, f)| c == "Mitt" && f.first().map(String::as_str) == Some("Mine")), "{found:?}");
    // A finite verb after a pronoun use stays quiet: it has a past tense, a noun plural has none.
    for text in ["Hver bor i sitt hus.", "Hvert hopper er stort."] {
        assert!(agreement(text, nb()).is_empty(), "{text}: {:?}", agreement(text, nb()));
    }
}

// Regression tests from the second review.

#[test]
fn a_definite_noun_that_is_also_a_past_tense_is_judged_by_what_follows() {
    // `kastet` is `kast` definite and `kaste` past: before punctuation or a function word it is
    // the noun.
    for text in ["Han fikk et kastet.", "Han gjorde et kastet i går."] {
        let found = agreement(text, nb());
        assert!(found.iter().any(|(c, f)| c == "et kastet" && f.first().map(String::as_str) == Some("et kast")), "{text}: {found:?}");
    }
}

#[test]
fn a_strong_verb_after_a_quantifier_or_possessive_stays_a_verb() {
    for text in ["Hver skriver sitt navn.", "Mine skriver bra."] {
        assert!(agreement(text, nb()).is_empty(), "{text}: {:?}", agreement(text, nb()));
    }
}

#[test]
fn an_address_at_the_start_keeps_its_case() {
    for text in ["www.nrk.no har nyheter.", "e-post@firma.no er adressen."] {
        let found = check_in_with(text, nb(), &AffixDict::default(), true);
        assert!(found.iter().all(|i| !i.message.starts_with("Stor forbokstav")), "{text}: {found:?}");
    }
}

#[test]
fn a_doubled_auxiliary_after_a_fronted_det_is_still_told() {
    assert!(fixes("Det har jeg har gjort før.", nb(), " har", ""));
    quiet("Jeg vet hva det er du er redd for.", nb());
}

#[test]
fn men_after_a_word_ending_the_first_clause_takes_a_comma() {
    assert!(fixes("Det var mange men få kom.", nb(), "mange", "mange,"));
    assert!(fixes("Han ble med men gikk tidlig.", nb(), "med", "med,"));
    quiet("Det var ingen men av det.", nb());
}

#[test]
fn og_before_an_infinitive_in_te_is_still_told() {
    assert_eq!(aa_og("Jeg prøver og vente.", nb()), [("og".to_string(), "å".to_string())]);
}

#[test]
fn a_neuter_noun_is_its_own_plural_after_a_plural_possessive() {
    assert!(agreement("Hun løste sine problem.", nb()).is_empty());
    assert!(agreement("Hun løste sine problemer.", nb()).is_empty());
    let found = agreement("Hun løste sitt problemer.", nb());
    assert!(found.iter().any(|(c, f)| c == "sitt" && f.first().map(String::as_str) == Some("sine")), "{found:?}");
    assert!(agreement("De solgte sine hus.", nb()).is_empty());
}

// Regression tests from the third review.

#[test]
fn an_infinitive_in_te_after_aa_is_left_alone() {
    for text in ["Han prøvde å sette seg.", "Hunden prøvde å bite meg."] {
        assert!(aa_og(text, nb()).is_empty(), "{text}: {:?}", aa_og(text, nb()));
    }
    assert_eq!(aa_og("Hun begynte å leser boka.", nb()), [("leser".to_string(), "lese".to_string())]);
}

#[test]
fn an_adjective_after_an_article_is_judged_by_its_noun() {
    assert!(agreement("Vi tok en kort tur.", nb()).is_empty(), "{:?}", agreement("Vi tok en kort tur.", nb()));
    assert!(!agreement("Han fikk en kort.", nb()).is_empty());
}

#[test]
fn a_noun_object_after_a_verb_that_takes_one_gets_no_aa() {
    assert!(aa_og("Vi trenger støtte.", nb()).is_empty(), "{:?}", aa_og("Vi trenger støtte.", nb()));
    assert!(aa_og("Hun foretrekker lese romaner.", nb()).iter().any(|(c, _)| c == "lese"));
}

#[test]
fn og_between_two_adjectives_is_left_alone() {
    assert!(aa_og("Det er vanskelig og krevende.", nb()).is_empty());
    assert_eq!(aa_og("Desserten er lett og lage.", nb()), [("og".to_string(), "å".to_string())]);
}

#[test]
fn a_singular_noun_in_er_is_not_a_plural() {
    for text in ["For hver seier fikk han penger.", "Det var min seier."] {
        assert!(agreement(text, nb()).is_empty(), "{text}: {:?}", agreement(text, nb()));
    }
}

#[test]
fn a_participle_before_a_possessive_is_not_a_definite_noun() {
    assert!(agreement("Jeg har kastet min.", nb()).is_empty(), "{:?}", agreement("Jeg har kastet min.", nb()));
    assert!(!agreement("Huset min er stort.", nb()).is_empty());
}

#[test]
fn a_year_ending_a_sentence_is_no_date() {
    for (text, word) in [("Det skjedde i 2024. Januar var kald.", "Januar"), ("Hun ble født i 1990. Mai var varm.", "Mai")] {
        assert!(marks(text, nb()).iter().all(|(c, _)| c != word), "{text}: {:?}", marks(text, nb()));
    }
    assert!(fixes("Han kommer 3. Mai i år.", nb(), "Mai", "mai"));
}

#[test]
fn initials_are_no_spaced_abbreviation() {
    assert!(marks("Forfatteren E. L. James skrev den.", nb()).is_empty(), "{:?}", marks("Forfatteren E. L. James skrev den.", nb()));
}

#[test]
fn a_name_with_an_inner_capital_after_a_sentence_keeps_its_case() {
    assert!(marks("Jeg kjøpte en telefon. iPhone er dyr.", nb()).is_empty(), "{:?}", marks("Jeg kjøpte en telefon. iPhone er dyr.", nb()));
}

#[test]
fn nynorsk_fixed_expressions_get_nynorsk_forms() {
    assert!(fixes("Det kjem ihvertfall.", nn(), "ihvertfall", "i kvart fall"));
    assert!(fixes("Det kommer ihvertfall.", nb(), "ihvertfall", "i hvert fall"));
    assert!(fixes("Vi visste det påforhånd.", nn(), "påforhånd", "på førehand"));
}

#[test]
fn a_date_keeps_its_no_break_space() {
    assert!(fixes("Vi feirer 17\u{A0}mai i sentrum.", nb(), "17\u{A0}mai", "17.\u{A0}mai"));
}

// Regression tests from the fourth review.

#[test]
fn an_adjective_in_en_before_a_noun_is_no_definite_noun() {
    assert!(agreement("Han var en liten gutt.", nb()).is_empty(), "{:?}", agreement("Han var en liten gutt.", nb()));
}

#[test]
fn an_infinitive_whose_present_is_not_r_is_left_after_aa() {
    for text in ["Det er godt å vite.", "Det er godt å måtte gå."] {
        assert!(aa_og(text, nb()).is_empty(), "{text}: {:?}", aa_og(text, nb()));
    }
}

#[test]
fn an_infinitive_after_a_modal_and_a_pronoun_or_adverb_is_not_joined() {
    for text in ["Skal vi gå tur i dag?", "Vil du drikke vann?", "Du må aldri drikke vann."] {
        assert!(joined(text, nb()).iter().all(|(_, f)| f != "gåtur" && f != "drikkevann"), "{text}: {:?}", joined(text, nb()));
    }
    assert!(joined("Vi spilte fot ball i går.", nb()).iter().any(|(_, f)| f == "fotball"));
}

#[test]
fn a_possessive_after_its_definite_noun_is_not_judged_by_the_next_word() {
    assert!(agreement("Huset mitt brann ned.", nb()).is_empty(), "{:?}", agreement("Huset mitt brann ned.", nb()));
}

#[test]
fn a_feminine_a_form_that_is_no_past_tense_allows_ei() {
    assert!(agreement("Hun tok ei skål.", nb()).is_empty(), "{:?}", agreement("Hun tok ei skål.", nb()));
    assert_eq!(agreement("Hun så ei bil.", nb()), [("ei bil".to_string(), vec!["en bil".to_string()])]);
}

#[test]
fn an_adjective_after_an_article_is_not_joined_to_its_noun() {
    assert!(
        joined("Han er en kjent mann i bygda.", nb()).iter().all(|(_, f)| f != "kjentmann"),
        "{:?}",
        joined("Han er en kjent mann i bygda.", nb())
    );
}

#[test]
fn a_second_adjective_before_a_noun_is_not_the_head() {
    assert!(agreement("Det var en ny lys ide.", nb()).is_empty(), "{:?}", agreement("Det var en ny lys ide.", nb()));
    assert!(!agreement("Hun kjøpte et ny bil.", nb()).is_empty());
}

// Regression tests from the fifth review.

#[test]
fn a_nynorsk_e_infinitive_after_aa_is_left_alone() {
    for text in ["Eg orkar ikkje å vente lenge.", "Det kjem til å koste mykje.", "Han lova å halde ord."] {
        assert!(aa_og(text, nn()).is_empty(), "{text}: {:?}", aa_og(text, nn()));
    }
}

#[test]
fn a_neuter_noun_in_en_of_its_own_is_no_definite_noun() {
    assert!(agreement("Hun la et laken over sofaen.", nb()).is_empty(), "{:?}", agreement("Hun la et laken over sofaen.", nb()));
    assert!(agreement("Han kjøpte en liten rød bil.", nb()).is_empty(), "{:?}", agreement("Han kjøpte en liten rød bil.", nb()));
}

#[test]
fn a_plural_possessive_before_a_common_noun_with_no_plural_ending_stands() {
    assert!(agreement("Hvor er mine sko?", nb()).is_empty(), "{:?}", agreement("Hvor er mine sko?", nb()));
}

#[test]
fn a_noun_object_after_any_trigger_gets_no_aa() {
    assert!(aa_og("Sjåføren unngikk skade i ulykken.", nb()).is_empty(), "{:?}", aa_og("Sjåføren unngikk skade i ulykken.", nb()));
}

#[test]
fn an_adjective_before_a_noun_is_not_joined_to_it() {
    for (text, compound) in [("Vask hendene i varmt vann.", "varmtvann"), ("Vi trenger frisk luft.", "friskluft")] {
        assert!(joined(text, nb()).iter().all(|(_, f)| f != compound), "{text}: {:?}", joined(text, nb()));
    }
}

#[test]
fn common_abbreviations_dont_end_a_sentence() {
    for text in ["Det sa han iflg. politiet i går.", "Det er dyrt ift. budsjettet vårt."] {
        assert!(marks(text, nb()).iter().all(|(_, f)| !f.starts_with(char::is_uppercase)), "{text}: {:?}", marks(text, nb()));
    }
}

#[test]
fn an_infinitive_after_a_noun_that_is_also_an_adjective_is_not_its_noun() {
    assert!(agreement("Vi så et lys blinke i mørket.", nb()).is_empty(), "{:?}", agreement("Vi så et lys blinke i mørket.", nb()));
}

#[test]
fn og_after_an_adjective_is_quiet_without_a_dictionary() {
    let found = check_in_with("Bilen er lett og moderne.", nb(), &AffixDict::default(), false);
    assert!(found.iter().all(|i| i.suggestions.first().map(String::as_str) != Some("å")), "{found:?}");
}

#[test]
fn a_word_before_og_or_a_noun_is_an_adjective_and_left_alone() {
    for text in ["Vi tok en kort og fin tur.", "Han kjøpte en nesten ny bil.", "Det skjer hvert femte år.", "Vi ses på vårt neste møte."] {
        assert!(agreement(text, nb()).is_empty(), "{text}: {:?}", agreement(text, nb()));
    }
}

#[test]
fn a_noun_after_an_adjective_pair_word_is_not_its_head_before_a_preposition() {
    assert!(agreement("Et lys ved vinduet.", nb()).is_empty(), "{:?}", agreement("Et lys ved vinduet.", nb()));
}

#[test]
fn an_adjective_before_a_noun_takes_no_aa() {
    assert!(aa_og("Jeg liker lyse farger.", nb()).is_empty(), "{:?}", aa_og("Jeg liker lyse farger.", nb()));
    assert!(aa_og("Hun foretrekker lese romaner.", nb()).iter().any(|(c, _)| c == "lese"));
}

#[test]
fn og_after_a_comparison_or_between_past_tenses_is_left_alone() {
    for text in ["Kom så fort som mulig og hente meg.", "Hun husket og fortalte alt."] {
        assert!(aa_og(text, nb()).is_empty(), "{text}: {:?}", aa_og(text, nb()));
    }
}

#[test]
fn a_past_tense_with_a_single_consonant_before_te_is_fixed_to_the_double() {
    assert_eq!(aa_og("Han begynte å spilte.", nb()), [("spilte".to_string(), "spille".to_string())]);
}

#[test]
fn more_abbreviations_continue_a_sentence_in_lower_case() {
    quiet("Det tar maks. to timer.", nb());
    quiet("Han kom tidl. i dag.", nb());
}

#[test]
fn round_six_false_positives_stay_quiet() {
    for text in [
        "Det krever respekt for og forståelse av andre.",
        "Vi gir råd for og støtte til familier.",
        "Vi vil ha bla bla bla.",
        "Vi spiser på Wendy's.",
        "Det er ingen om og men.",
    ] {
        assert!(aa_og(text, nb()).is_empty(), "{text}");
        quiet(text, nb());
    }
}

#[test]
fn round_seven_false_positives_stay_quiet() {
    for text in [
        "Det var greit og så gikk vi hjem.",
        "Vi viser respekt for og tro på andre.",
        "Det var veldig veldig fint.",
        "Mannen han han snakket med var syk.",
        "Han fikk livslange men etter ulykken.",
        "Han fikk psykiske men.",
    ] {
        assert!(aa_og(text, nb()).is_empty(), "{text}: {:?}", aa_og(text, nb()));
        quiet(text, nb());
    }
    assert!(fixes("Han kom men ble ikke lenge.", nb(), "kom", "kom,"));
}

#[test]
fn round_eight_false_positives_stay_quiet() {
    for text in [
        "Etter mye om og men ble vi enige.",
        "Hipp hipp hurra for deg!",
        "Den som vil vil klare det.",
        "Prisen er 1000 kr inkl. mva. og frakt.",
        "Vi feiret St. Patrick's Day og Valentine's Day.",
        "Alle ler, til og med de, hver gang.",
        "Det er forøvrig greit, og forsåvidt også tilogmed fint.",
    ] {
        quiet(text, nb());
    }
}

#[test]
fn round_nine_false_positives_stay_quiet() {
    for text in ["Folk som har det har det bra.", "Den som kan det kan det.", "Det som var var godt.", "Hr. og fru Hansen kom."] {
        quiet(text, nb());
    }
}

#[test]
fn round_ten_false_positives_stay_quiet() {
    for text in [
        "Hun snudde seg. – Kommer du? lurte hun.",
        "Han kom inn. – Hva skjer? sier han.",
        "Hans ønsker og vilje ble ignorert.",
        "Det han gjorde gjorde meg sint.",
        "Det jeg har har jeg fått av mor.",
        "Slik vi har det har vi det bra.",
        "Leiligheten ligger i 2. etg. og har balkong.",
        "Vi tok 5 ml. av væsken.",
    ] {
        quiet(text, nb());
        assert!(aa_og(text, nb()).is_empty(), "{text}");
    }
}

#[test]
fn a_verb_ending_a_relative_clause_may_repeat() {
    for text in [
        "Barna som leker leker ute.",
        "Alle som vet vet det.",
        "Det hun sa sa meg ingenting.",
        "Det Ola gjorde gjorde meg sint.",
        "Han kom mao. at han var syk.",
    ] {
        quiet(text, nb());
    }
    assert!(fixes("Jeg tror tror det.", nb(), "tror tror", "tror"));
}

#[test]
fn a_verb_with_an_agent_noun_homograph_is_no_head_noun() {
    assert!(agreement("Et dyr vandrer i skogen.", nb()).is_empty(), "{:?}", agreement("Et dyr vandrer i skogen.", nb()));
}

#[test]
fn et_al_and_vs_continue_a_sentence_in_lower_case() {
    quiet("Hansen et al. viste at dette stemmer.", nb());
    quiet("Vi diskuterte fotball vs. håndball.", nb());
}

#[test]
fn a_sad_emoticon_is_no_parenthesis() {
    quiet("Vi tapte :( Men det gikk bra.", nb());
    assert!(fixes("Se ( dette) her.", nb(), "( ", "("));
}

#[test]
fn round_fifteen_false_positives_stay_quiet() {
    for text in ["I vår åpner butikken.", "Et dyr døde i skogen."] {
        assert!(agreement(text, nb()).is_empty(), "{text}: {:?}", agreement(text, nb()));
    }
    for text in ["Møtet er ons. kl. 12 i dag.", "Firmaet har org. nr. 999 888 777.", "Treningen er tirs. og tors."] {
        quiet(text, nb());
    }
}

#[test]
fn a_participle_in_t_is_no_definite_noun_before_a_possessive() {
    for text in ["Jeg har allerede kjøpt min.", "Har du kjøpt din?"] {
        assert!(agreement(text, nb()).is_empty(), "{text}: {:?}", agreement(text, nb()));
    }
    quiet("Okei okei, jeg kommer.", nb());
}

#[test]
fn an_omitted_at_leaves_er_and_var_alone() {
    for text in ["Problemet er det er for dyrt.", "Poenget var det var for sent.", "Men men, sånn er livet."] {
        quiet(text, nb());
    }
}

#[test]
fn round_eighteen_false_positives_stay_quiet() {
    for text in ["Hytta ligger 800 moh. og har fin utsikt.", "Hun er kst. direktør og leder avdelingen."] {
        quiet(text, nb());
    }
    let text = "Åpent Mandag - Fredag 8-16.";
    let found = check_in(text, nb(), false);
    assert!(found.iter().all(|i| &text[i.start..i.end] != "Fredag"), "{found:?}");
}

#[test]
fn round_nineteen_false_positives_stay_quiet() {
    assert!(aa_og("Hun glemte møte i går.", nb()).is_empty(), "{:?}", aa_og("Hun glemte møte i går.", nb()));
    quiet("«Vi går.» sa han.", nb());
}

#[test]
fn som_som_regel_is_no_repeat() {
    quiet("Han er den som som regel vinner.", nb());
}

#[test]
fn round_cr_false_positives_stay_quiet() {
    // A weekday after `3.` starts a sentence; only a month follows a date's period.
    assert!(marks("Jeg valgte nummer 3. Mandag kommer svaret.", nb()).is_empty());
    assert!(fixes("Møtet er 3. Mai.", nb(), "Mai", "mai"));
    // An address keeps its case after a sentence end.
    assert!(marks("Sjekk dette. www.nrk.no har nyheter.", nb()).is_empty());
    // `tro` is a noun too.
    assert!(aa_og("Ønsker og tro preger debatten.", nb()).is_empty());
    assert!(aa_og("Han ønsker og vil.", nb()).is_empty());
    // `til og med de,` and `om og men` still work from the neighbouring words.
    quiet("Alle kom, til og med de, som var syke.", nb());
    quiet("Det er mye om og men her.", nb());
}

#[test]
fn a_doubled_auxiliary_is_told_across_a_sentence_end_and_deleted() {
    let text = "Jeg så det. Er du er hjemme?";
    let issues = check_in(text, nb(), false);
    // The fix is an explicit deletion, not a missing suggestion.
    assert!(issues.iter().any(|i| text[i.start..i.end].trim() == "er" && i.suggestions.first().map(String::as_str) == Some("")), "{issues:?}");
}

#[test]
fn stor_agrees_with_the_article() {
    let found = agreement("Hun kjøpte et stor hus.", nb());
    assert!(found.iter().any(|(c, f)| c.contains("stor") && f.first().map(String::as_str) == Some("et stort hus")), "{found:?}");
    assert!(agreement("Hun kjøpte et stort hus.", nb()).is_empty());
}

#[test]
fn a_cleft_keeps_its_clause_across_extra_spaces() {
    let text = "Jeg vet hva det  er du er redd for.";
    let issues = check_in(text, nb(), false);
    // No deletion removes the second `er` (a separate fix for the double space is fine).
    let second = text.find("er du er").unwrap() + "er du ".len();
    assert!(issues.iter().all(|i| !(i.start <= second && i.end >= second + 2 && i.suggestions.first().is_some_and(String::is_empty))), "{issues:?}");
}

#[test]
fn a_fixed_expression_inside_an_address_is_left_alone() {
    quiet("Se https://idag.no eller idag@example.no.", nb());
    assert!(fixes("Vi drar idag.", nb(), "idag", "i dag"));
}

#[test]
fn a_subjectless_past_tense_before_og_is_the_noun() {
    assert!(aa_og("Hatet og sinne preger debatten.", nb()).is_empty());
    assert!(!aa_og("Han hatet og danse.", nb()).is_empty());
}

#[test]
fn a_relative_clause_before_a_doubled_auxiliary_is_left_alone() {
    quiet("De som allerede har den har fått beskjed.", nb());
}

#[test]
fn day_and_month_names_in_paths_and_addresses_keep_their_case() {
    for text in [
        "Se https://no.wikipedia.org/wiki/Mandag for mer.",
        "Se https://example.com/Januar/rapport.pdf",
        "Mail til Mandag@firma.no i dag.",
        "Se Rapport_Januar og Rapport_Februar.",
    ] {
        quiet(text, nb());
    }
    assert!(fixes("Vi møtes i Mandag.", nb(), "Mandag", "mandag"));
}

#[test]
fn english_possessive_brand_names_keep_their_apostrophe() {
    for text in ["Moody's har senket ratingen.", "Han forsikret seg hos Lloyd's i London."] {
        quiet(text, nb());
    }
}

#[test]
fn an_adjective_plural_that_is_also_an_infinitive_stays_before_a_noun() {
    assert!(aa_og("Vi trenger åpne dører.", nb()).is_empty());
    // `varme` is a verb as well as an adjective plural, and `klær` has no gender to read.
    assert!(marks_with_dict("Vi trenger varme klær.", nb()).is_empty());
}

#[test]
fn emphasis_repeats_and_a_clause_opener_keep_the_repeated_word() {
    for text in
        ["Tusen tusen takk for hjelpen!", "Det var en lang lang tid siden.", "Når han kommer kommer vi sammen.", "Hvis du vil vil jeg hjelpe deg."]
    {
        quiet(text, nb());
    }
    assert!(fixes("Han kom kom hjem.", nb(), "kom kom", "kom"));
}

/// Each issue as the text it covers and its first suggestion, against the test dictionary.
fn marks_with_dict(text: &str, lang: ProofLang) -> Vec<(String, String)> {
    let d = super::test_dict::dictionary();
    check_in_with(text, lang, &d, false)
        .into_iter()
        .map(|i| (text.get(i.start..i.end).unwrap().to_string(), i.suggestions.first().cloned().unwrap_or_default()))
        .collect()
}

#[test]
fn det_before_men_ending_a_clause_takes_a_comma() {
    assert!(fixes("Jeg vet det men sier ingenting.", nb(), "det", "det,"));
    quiet("Han fikk det men av ulykken.", nb());
}

#[test]
fn faar_after_a_word_of_quantity_is_the_noun_not_a_doubled_auxiliary() {
    quiet("Vi vet hvor mange får de får.", nb());
    assert!(fixes("Da får du får det.", nb(), " får", ""));
}

#[test]
fn a_fronted_adverb_before_a_doubled_er_is_no_noun_subject() {
    assert!(fixes("Endelig er du er hjemme.", nb(), " er", ""));
    assert!(fixes("Heldigvis er du er hjemme.", nb(), " er", ""));
    quiet("Problemet er det er for dyrt.", nb());
}

#[test]
fn som_in_an_earlier_sentence_does_not_hide_a_doubled_auxiliary() {
    assert!(fixes("Som før. I dag har jeg har vært der.", nb(), " har", ""));
    quiet("De som allerede har den har fått beskjed.", nb());
}

#[test]
fn a_past_tense_before_more_spaces_than_one_stays_a_verb() {
    let found = marks_with_dict("Hvis en kastet  ballen, kunne de se det.", nb());
    assert!(found.iter().all(|(c, _)| c != "en kastet"), "{found:?}");
}

#[test]
fn a_possessive_before_a_clause_verb_ends_its_phrase() {
    assert!(marks_with_dict("Bilen ditt står ute.", nb()).contains(&("ditt".to_string(), "din".to_string())));
    assert!(marks_with_dict("Han kastet min ball.", nb()).is_empty());
}

#[test]
fn an_infinitive_in_te_with_a_present_tense_after_a_past_takes_aa() {
    assert_eq!(aa_og("Jeg prøvde og vente.", nb()), [("og".to_string(), "å".to_string())]);
    assert!(aa_og("Hun prøvde og greide det.", nb()).is_empty());
}

#[test]
fn an_adjective_like_infinitive_before_og_and_a_verb_takes_aa() {
    assert_eq!(aa_og("Jeg liker åpne og lukke døren.", nb()), [("åpne".to_string(), "å åpne".to_string())]);
    assert!(aa_og("Vi trenger åpne dører.", nb()).is_empty());
}

#[test]
fn a_fixed_expression_reaching_into_an_address_is_left_alone() {
    // The `i mot` that runs into `mot@example.no` is part of the address; one before it is not.
    for text in ["idag/i mot@example.no", "i mot/i mot@example.no"] {
        let in_address = text.rfind("i mot").unwrap();
        let issues = check_in(text, nb(), false);
        assert!(issues.iter().all(|i| i.end <= in_address), "{text}: {issues:?}");
    }
    assert!(fixes("i mot, i mot@example.no", nb(), "i mot", "imot"));
}

#[test]
fn a_repeated_noun_after_a_preposition_or_adverb_is_still_told() {
    assert!(fixes("Han kom etter middag middag.", nb(), "middag middag", "middag"));
    assert!(fixes("Nå leser jeg boka boka.", nb(), "boka boka", "boka"));
    quiet("Når han kommer kommer vi sammen.", nb());
}

#[test]
fn nynorsk_utifraa_as_an_adjective_or_adverb_stays_one_word() {
    for text in ["Ho er utifrå flink.", "Det var ei utifrå bragd."] {
        quiet(text, nn());
    }
    assert!(fixes("Vi gjorde det utifrå det han sa.", nn(), "utifrå", "ut frå"));
}

#[test]
fn an_abbreviation_or_a_genitive_inside_an_address_is_left_alone() {
    for text in ["Send til p.g.a.+tag@example.no.", "Send til ola's@example.no."] {
        quiet(text, nb());
    }
    assert!(fixes("Det ble avlyst p.g.a. været.", nb(), "p.g.a.", "pga."));
    assert!(fixes("Dette er Ola's bil.", nb(), "Ola's", "Olas"));
}

#[test]
fn a_verb_ending_a_clause_before_a_noun_subject_may_repeat() {
    quiet("Når barna leker leker foreldrene også.", nb());
    // `Nå` is an adverb before a main clause here (`leser jeg`), and `jeg fikk` belongs to `boka`.
    assert!(fixes("Nå leser jeg boka boka jeg fikk.", nb(), "boka boka", "boka"));
}

#[test]
fn a_possessive_after_a_sentence_end_takes_its_own_noun() {
    let found = marks_with_dict("Hun kjøpte huset. Sin romaner solgte godt.", nb());
    assert!(found.contains(&("Sin".to_string(), "Sine".to_string())), "{found:?}");
}

#[test]
fn a_possessive_before_its_noun_across_more_spaces_than_one_is_left_alone() {
    let found = marks_with_dict("Jeg tok bilen mitt  ball.", nb());
    assert!(found.iter().all(|(c, _)| c != "mitt"), "{found:?}");
}

#[test]
fn a_past_tense_in_et_after_a_preposition_is_a_noun_before_og() {
    let bare = |text: &str| check_in_with(text, nb(), &AffixDict::default(), false);
    assert!(bare("Hun skrev om hatet og sinne hun følte.").is_empty());
    assert!(bare("Han hatet og danse.").iter().any(|i| i.suggestions.first().map(String::as_str) == Some("å")));
}

#[test]
fn a_present_tense_after_aa_is_told_before_a_noun_object_that_is_also_an_infinitive() {
    assert_eq!(aa_og("Hun begynte å selger ro og velvære.", nb()), [("selger".to_string(), "selge".to_string())]);
    assert!(aa_og("Hun begynte å raskt lese.", nb()).is_empty());
}

#[test]
fn som_anywhere_earlier_in_the_sentence_keeps_a_doubled_auxiliary() {
    quiet("De som til tross for alt har den har fått beskjed.", nb());
}

#[test]
fn an_adjective_before_a_hyphenated_capitalised_or_numbered_noun_keeps_its_article() {
    for text in [
        "Jeg sendte en kort e-post.",
        "Jeg sendte en kort SMS.",
        "Han skrev en kort Oslo-tur.",
        "Vi tok en kort 5-minutters pause.",
        "Han kjøpte en dyr TV.",
        "Hun har en dyr 4K-skjerm.",
    ] {
        assert!(agreement(text, nb()).is_empty(), "{text:?}: {:?}", agreement(text, nb()));
    }
}

#[test]
fn a_bare_verb_before_a_noun_is_not_joined_into_a_compound() {
    for text in ["Gå tur med hunden i dag.", "La oss gå tur.", "Jeg gidder ikke gå tur.", "Etter middag skal vi alle gå tur."] {
        assert!(!marks_with_dict(text, nb()).iter().any(|(c, _)| c.to_lowercase().contains("gå tur")), "{text:?}");
    }
    assert!(marks_with_dict("Vi liker fot ball.", nb()).iter().any(|(_, f)| f == "fotball"));
}

#[test]
fn a_file_name_path_or_hashtag_is_left_alone() {
    for text in [
        "Åpne filen idag.txt og les den.",
        "Filen heter notater_idag.docx.",
        "Se mappen /home/ola/idag/ferdig for mer.",
        "Bruk #idag som emneknagg.",
        "Hashtaggen #etterhvert er populær.",
        "Det ble sagt at idag.no er ledig.",
        "Se vedlegg Mandag.pdf.",
        "Last ned Januar.xlsx i dag.",
        "Filen heter i mot.txt og er stor.",
        "Bruk #i mot som emneknagg.",
        "Se notater_i mot.docx.",
        "Filen idag_notater.txt er borte.",
        "Gå til C:\\idag\\x nå.",
        "Se www.idag for mer.",
        "Skriv til ola@idag.no nå.",
    ] {
        quiet(text, nb());
    }
    assert!(fixes("Vi kommer idag.", nb(), "idag", "i dag"));
}

#[test]
fn a_past_tense_before_a_possessive_is_a_verb_with_an_object() {
    for text in ["Han kastet min i søpla.", "Hun kastet din."] {
        assert!(agreement(text, nb()).is_empty(), "{text:?}: {:?}", agreement(text, nb()));
    }
}

#[test]
fn a_verb_before_a_noun_stays_apart_whatever_precedes_it() {
    assert!(marks_with_dict("Jeg liker lese bok.", nb()).iter().all(|(_, f)| f != "lesebok"));
    assert!(marks_with_dict("Jeg liker lesebok.", nb()).is_empty());
}

#[test]
fn a_neuter_noun_that_is_also_a_past_tense_still_agrees_with_its_possessive() {
    // `kast` has the past tense `kastet`; after a subject `kastet min` is a verb, after a verb or preposition a noun.
    assert!(agreement("Jeg elsker kastet min.", nb()).iter().any(|(c, f)| c == "min" && f.first().map(String::as_str) == Some("mitt")));
    assert!(agreement("Han kastet min i søpla.", nb()).is_empty());
}

#[test]
fn a_capitalised_word_ending_the_last_sentence_is_no_subject() {
    assert!(agreement("Jeg bor i Oslo. Huset min er stort.", nb()).iter().any(|(c, f)| c == "min" && f.first().map(String::as_str) == Some("mitt")));
}

#[test]
fn interjections_and_sounds_repeated_on_purpose_are_left_alone() {
    for text in ["Ho ho ho, god jul!", "Hm hm, det kan stemme.", "Uff uff, så ille.", "Mjau mjau sa katten.", "Han sa vov vov.", "Fint fint."] {
        quiet(text, nb());
    }
    assert!(fixes("Jeg liker liker kaffe.", nb(), "liker liker", "liker"));
}

#[test]
fn minutes_a_verb_after_a_noun_and_a_row_of_adjectives_are_not_agreement_errors() {
    // `min` after a number is minutes.
    assert!(agreement("Vi har et 30 min møte i morgen.", nb()).is_empty());
    // `løp` is a verb here, though also a neuter noun.
    assert!(agreement("Et dyr løp over veien.", nb()).is_empty());
    // `gode` is an adjective in a row, though also a neuter noun.
    assert!(agreement("Hun er min gode gamle venn.", nb()).is_empty());
    assert!(agreement("Han kjøpte min bok.", nb()).is_empty());
}

#[test]
fn a_noun_before_a_verb_that_is_also_a_noun_keeps_its_article_without_a_function_word() {
    for text in ["Et dyr løp.", "Et dyr løp fort bort.", "Hun så at et dyr løp."] {
        assert!(agreement(text, nb()).is_empty(), "{text:?}: {:?}", agreement(text, nb()));
    }
}

#[test]
fn one_before_a_verb_and_a_row_of_adjectives_keep_their_article() {
    // `en` is "one", `lukke` an infinitive whose participle looks like a neuter definite form.
    assert!(agreement("Her kan en lukke døren.", nb()).is_empty());
    for text in ["Det var en kort, men fin tur.", "Han kjøpte en dyr ny bil.", "Vi så en lys rød kveld."] {
        assert!(agreement(text, nb()).is_empty(), "{text:?}: {:?}", agreement(text, nb()));
    }
}

#[test]
fn for_og_after_a_verb_joins_two_verbs() {
    assert!(aa_og("Vi må lese for og lese mer.", nb()).is_empty());
    assert!(!aa_og("Hun dro dit for og lese boka.", nb()).is_empty());
}

#[test]
fn round_thirty_false_positives_stay_quiet() {
    // A participle in `-et` of a verb in `-e` is no definite noun (`åpnet`, `åpne`/`åpner`).
    assert!(agreement("Vi har et åpnet rom.", nb()).is_empty());
    // `en` is still a wrong article before a noun with no word after it.
    assert!(!agreement("Han fikk en hente.", nb()).is_empty());
    // After a subordinator `en` before a word with a participle is "one" (`kaste`/`kastet`).
    assert!(agreement("Når en kastet ballen, ble det stille.", nb()).is_empty());
    // A strong past tense with a participle in `-et` (`skrev`, `skrevet`).
    assert!(agreement("Hvis en skrev feil, ble det stille.", nb()).is_empty());
}

#[test]
fn an_adjective_plural_before_a_plain_noun_gets_no_aa() {
    // `åpne` is an adjective plural before `dører`, and `dører` has no gender the rule can read here.
    assert!(aa_og("Vi trenger åpne dører.", nb()).is_empty());
}

#[test]
fn round_thirty_one_false_positives_stay_quiet() {
    for text in ["Hun mistet håpet og drømmene sine.", "Han oppfylte ønsket og behovene mine.", "Det finnes bestemte og viktige regler."] {
        assert!(aa_og(text, nb()).is_empty(), "{text:?}: {:?}", aa_og(text, nb()));
        // Without a dictionary too.
        quiet(text, nb());
    }
    assert!(aa_og("Ho miste håpet og draumane sine.", nn()).is_empty());
    quiet("Ho miste håpet og draumane sine.", nn());
    assert!(aa_og("Han håpet og dro å handle.", nb()).iter().all(|(c, _)| c != "håpet og"));
    // `like` is an adjective or adverb, so it needs no `å` after a verb that takes one.
    assert!(marks_with_dict("Han liker like mye kaffe som te.", nb()).is_empty());
    for text in ["Uten hvis og men må du betale.", "Det er ingen hvis eller men i denne saken."] {
        quiet(text, nb());
    }
}

#[test]
fn round_thirty_two_false_positives_stay_quiet() {
    // Nynorsk past tenses in `-de`/`-te` after a past-tense trigger are not infinitives.
    for text in ["Eg håpa og trudde det skulle gå bra.", "Ho prøvde og kjøpte ein ny bil.", "Ho slutta og meinte noko anna."] {
        assert!(aa_og(text, nn()).is_empty(), "{text:?}: {:?}", aa_og(text, nn()));
        quiet(text, nn());
    }
    // List labels are no sentence starts.
    for text in
        ["Oppgave 1. a) Beregn arealet. b) Beregn omkretsen. c) Tegn figuren.", "Punkt i) første. ii) andre.", "Kapittel 3. (a) første. (b) andre."]
    {
        quiet(text, nb());
    }
    quiet("Ho miste håpa og draumane sine.", nn());
}

#[test]
fn a_nynorsk_te_or_de_word_is_a_past_tense_unless_it_is_an_a_verb_infinitive() {
    assert!(aa_og("Eg håpa og trudde det skulle gå bra.", nn()).is_empty());
    assert!(!aa_og("Ho prøvde og starte bilen.", nn()).is_empty());
}

#[test]
fn round_thirty_five_false_positives_stay_quiet() {
    for text in ["Bestemte og viktige regler gjelder her.", "Vi har de bestemte og viktige reglene.", "Men bestemte og viktige regler gjelder her."] {
        quiet(text, nb());
    }
    for text in [
        "Hehe ;p",
        "Takk for i dag ;*",
        "Rom for 4 pers. koster 1200 kr. pr. natt.",
        "Vi booket et 2 pers. rom på hotellet.",
        "Natta natta, sov godt.",
    ] {
        quiet(text, nb());
    }
    // Nynorsk is `av stad`, never `av sted`.
    assert!(!marks("Dei reiste avsted tidleg.", nn()).iter().any(|(_, f)| f == "av sted"));
    assert!(fixes("Han dro avsted.", nb(), "avsted", "av sted"));
    assert!(fixes("Dei reiste avstad.", nn(), "avstad", "av stad"));
}

#[test]
fn a_past_tense_opening_a_clause_is_the_noun_without_a_dictionary_too() {
    // Without a dictionary only the clause-start guard keeps these quiet.
    let bare = |text: &str| check_in_with(text, nb(), &AffixDict::default(), false);
    assert!(bare("Hatet og sinne preger debatten.").is_empty());
    assert!(bare("Vi snakket om det. Hatet og sinne var tydelig.").is_empty());
    assert!(quiet_nn_utifraa());
}

fn quiet_nn_utifraa() -> bool {
    ["Dei kom utifrå.", "Ho var heilt utifrå."].iter().all(|t| marks(t, nn()).is_empty())
}

#[test]
fn an_adjective_before_a_noun_with_two_definite_forms_keeps_its_article() {
    // `film` has `-en` and `-et`, so its gender is unreadable; `kort` must not be read as the noun.
    for text in ["Vi så en kort film.", "Vi hadde en kort samtale."] {
        assert!(marks_with_dict(text, nb()).is_empty(), "{text}");
    }
}

#[test]
fn a_nynorsk_dei_bestemte_og_is_not_an_infinitive() {
    quiet("Dei bestemte og viktige reglane gjeld.", nn());
}

#[test]
fn a_verb_whose_imperative_drops_a_doubled_consonant_is_not_a_noun_plural() {
    // `kommer` is `komme` + `r`; the imperative is `kom`, and the participle `kommet` must not make
    // `komm` look like a neuter noun.
    for text in ["Vår kommer tidlig i år.", "Min kommer i morgen.", "Vi håper at vår kommer tidlig."] {
        assert!(marks_with_dict(text, nb()).is_empty(), "{text}");
    }
}
