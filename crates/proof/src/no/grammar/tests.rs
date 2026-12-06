use super::*;

fn nb() -> ProofLang {
    ProofLang::from_tag(Some("nb-NO"))
}

fn nn() -> ProofLang {
    ProofLang::from_tag(Some("nn-NO"))
}

/// Each issue as the text it covers and its first suggestion.
fn marks(text: &str, lang: ProofLang) -> Vec<(String, String)> {
    check_in(text, lang)
        .into_iter()
        .map(|i| (text.get(i.start..i.end).unwrap().to_string(), i.suggestions.first().cloned().unwrap_or_default()))
        .collect()
}

/// Is `covered` marked in `text`, with `fix` as the first suggestion?
fn fixes(text: &str, lang: ProofLang, covered: &str, fix: &str) -> bool {
    marks(text, lang).iter().any(|(c, f)| c == covered && f == fix)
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
    assert!(fixes("Han gikk å tenker på det.", nb(), "å", "og"));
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
    // Nynorsk's own pronouns: `de` (you-all, subject) takes `dykk`, `ho` (she) takes `henne`.
    assert!(fixes("Han bur saman med de.", nn(), "de", "dykk"));
    assert!(fixes("Pakken ligg med ho, ikkje deg.", nn(), "ho", "henne"));
    // Nynorsk's own spellings of `uten`/`fra` are prepositions too.
    assert!(fixes("Ho dreg utan de.", nn(), "de", "dykk"));
    assert!(fixes("Pakken kom frå ho.", nn(), "ho", "henne"));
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
    for text in ["Han kom, men ble ikke lenge.", "Men hva skjer nå?", "Han fikk et varig men av ulykken."] {
        quiet(text, nb());
    }
}

#[test]
fn a_doubled_auxiliary_around_its_subject_is_removed() {
    assert!(fixes("I dag har jeg har vært der.", nb(), " har", ""));
    assert!(fixes("Ho skulle ho skulle koma.", nn(), " skulle", ""));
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
    let (b, n) = (check_in(text, nb()), check_in(text, nn()));
    assert_eq!(b.iter().map(|i| (i.start, i.end)).collect::<Vec<_>>(), n.iter().map(|i| (i.start, i.end)).collect::<Vec<_>>());
    assert!(b.iter().zip(&n).any(|(x, y)| x.message != y.message), "Nynorsk text gets Nynorsk messages");
    assert!(b.iter().all(|i| i.lang == nb()) && n.iter().all(|i| i.lang == nn()));
    assert!(check_in(text, ProofLang::from_tag(Some("sv-SE"))).is_empty());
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
    check_in_with(text, lang, &d)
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
        let split: Vec<Issue> = check_in_with(text, nb(), &d).into_iter().filter(|i| i.message.starts_with("Sammensatt")).collect();
        assert!(split.is_empty(), "{text}: {split:?}");
    }
    // Without a dictionary the rule is off.
    assert!(check_in_with("Vi spilte fot ball i går.", nb(), &AffixDict::default()).is_empty());
}

/// Each `å`/`og` issue (the ones whose fix is `å`, `og` or an infinitive) as the text it covers
/// and its fix, against the test dictionary.
fn aa_og(text: &str, lang: ProofLang) -> Vec<(String, String)> {
    let d = super::test_dict::dictionary();
    check_in_with(text, lang, &d)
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
    assert!(fixes("Jeg liker og danse.", nb(), "og", "å"));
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
    assert!(check_in_with("Hun begynte å leser boka.", nb(), &AffixDict::default()).is_empty());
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
    assert!(check_in_with("Vi begynte danse.", nb(), &AffixDict::default()).is_empty());
}

/// Each agreement issue as the text it covers and its suggestions, against the test dictionary.
fn agreement(text: &str, lang: ProofLang) -> Vec<(String, Vec<String>)> {
    let d = super::test_dict::dictionary();
    check_in_with(text, lang, &d)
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
    // Nynorsk: the definite form doesn't tell `ein` from `ei`, so both are offered.
    let found = agreement("Dei såg eit bil.", nn());
    assert!(found.iter().any(|(_, f)| f.contains(&"ein bil".to_string()) && f.contains(&"ei bil".to_string())), "{found:?}");
    // A noun of both genders or none, and a present-tense verb after `en` ("one").
    for text in ["Vi kjøpte et hus.", "Det er en bil.", "Det var et bad.", "Det var en bad.", "Som en bor i byen, vet en det."] {
        assert!(agreement(text, nb()).is_empty(), "{text}: {:?}", agreement(text, nb()));
    }
    assert!(check_in_with("Vi kjøpte en hus.", nb(), &AffixDict::default()).is_empty());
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
