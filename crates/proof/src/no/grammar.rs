//! Norwegian grammar and orthography checks for Bokmål and Nynorsk: cheap, rule-based and tuned
//! to stay quiet when unsure (a missed mistake costs less than a wrong mark on correct text).
//! Messages are in the variety of the text.
//!
//! - **Days, months and currencies in lower case** mid-sentence (`på Mandag` → `på mandag`,
//!   `i Januar`, `200 Kroner`). Never at the start of a sentence, a quotation or a heading, and
//!   never in capitals. Words that are also names (`Mai`, `August`, `Mars`, `Juni`, `Juli`) only after a number
//!   (`3. Mai`); currencies only after a number (`Euro 2024` is a name).
//! - **Day of the month with a period** (`17 mai` → `17. mai`).
//! - **Fixed expressions written apart** (`idag` → `i dag`, `påny` → `på ny`, `etterhvert` →
//!   `etter hvert`) and **written together** (`i mot` → `imot`, `til bake` → `tilbake`), from
//!   closed lists of forms that are wrong wherever they stand.
//! - **Abbreviations**: spaced or over-punctuated forms (`f. eks.` → `f.eks.`, `d.v.s.` →
//!   `dvs.`, `o.s.v.` → `osv.`; Nynorsk `t. d.` → `t.d.`) and a preposition the abbreviation
//!   already holds (`pga. av` → `pga.`, `mht. til` → `mht.`).
//! - **Genitive without an apostrophe** (`Ola's` → `Olas`), and only an apostrophe after `s`,
//!   `x` and `z` (`Hans's` → `Hans'`). Capitals-only words, names with an inner capital
//!   (`McDonald's`) and English contractions (`it's`) stay quiet.
//! - **`å` and `og`** ([`infinitive`]): `og` joins two verbs in the same form (`sitter å leser` →
//!   `sitter og leser`) and two names (`Petra å Petter`); `å` marks an infinitive (`liker og
//!   danse` → `liker å danse`, `for og se`), and the verb after it is one (`begynte å leser` →
//!   `å lese`; with a dictionary).
//! - **Object form after a preposition**, where the pronoun ends the phrase (`med de.` → `med
//!   dem.`, `hos jeg,` → `hos meg,`; Nynorsk `med ho` stays, `med de.` → `med dykk.`). `han`,
//!   `det` and Nynorsk `dei` are the same pronoun both ways; `være på du` is an idiom.
//! - **Comma before `men`** (`Han kom men ble ikke lenge` → `Han kom, men ble ikke lenge`), except
//!   where it starts a sentence or the word before it makes `men` the noun (a lasting injury:
//!   `et varig men`), not the conjunction.
//! - **Særskriving, a compound written as two words** (`fot ball` → `fotball`, `barne hage` →
//!   `barnehage`): only when the joined word is one the dictionary lists itself (a lexicalized
//!   compound or a form of one; never one it would only build by compounding) and the second
//!   word is known. Function words, adjectives that also make a phrase with the noun (`en stor
//!   mann`, `fri tid`), an infinitive after `å` or a modal verb (`skal lese bok`), a bare verb before a noun (`gå tur`,
//!   `lese bok`) and names stay
//!   quiet. Without a dictionary the rule is off.
//! - **Spacing**: a space before `,` `.` `;` `:` `!` `?`, inside parentheses, or doubled.
//! - **Repeated word** (`er er`), except repetitions Norwegian makes on purpose (`ja ja`,
//!   `det det handler om`, `der der`).
//! - **Capital letter at the start of a sentence** after `.` `!` `?`, knowing Norwegian
//!   abbreviations (`f.eks.`, `bl.a.`, `kl.`, `nr.`), dates (`17. mai`), initials and dialogue
//!   (`– Kommer du? spurte hun.`).
//!
//! - **Agreement in noun phrases** ([`agreement`]): the indefinite article (`en hus` → `et hus`)
//!   and a possessive after a definite noun (`bilen ditt` → `bilen din`), with gender read from
//!   the dictionary's definite forms.
//! - **Word order** ([`word_order`]): one narrow slip, an auxiliary or modal verb typed twice
//!   around its subject pronoun (`I dag har jeg har vært der` → `... har jeg vært der`). Full
//!   verb-second checking and indirect-question order need a tagger this crate doesn't have.
//!
//! No comma rule for clauses joined by `og`/`eller`, or after a fronted subordinate clause: both
//! need to tell a main clause from a phrase, which needs word classes the dictionaries don't
//! carry. Style refinements (anglicisms, over-formal words) are a separate, optional tier: see
//! [`super::style`], reached only through [`crate::check_style_in`].

use super::Variety;
use crate::affix::AffixDict;
use crate::{Issue, IssueKind, ProofLang, words};

/// A message in Bokmål or Nynorsk.
fn say(v: Variety, nb: &str, nn: &str) -> String {
    match v {
        Variety::Bokmal => nb.to_string(),
        Variety::Nynorsk => nn.to_string(),
    }
}

fn issue(start: usize, end: usize, message: String, suggestions: Vec<String>, lang: ProofLang) -> Issue {
    Issue { start, end, kind: IssueKind::Grammar, message, suggestions, lang }
}

/// `w` with its first letter in upper case.
fn capitalized(w: &str) -> String {
    let mut c = w.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// `fixed` in the case of `original`'s first letter (`Idag` → `I dag`).
fn same_case(original: &str, fixed: &str) -> String {
    if original.chars().next().is_some_and(char::is_uppercase) { capitalized(fixed) } else { fixed.to_string() }
}

/// Is `w` a word with a capital first letter and no other capitals (`Mandag`, not `MANDAG`)?
fn initial_capital(w: &str) -> bool {
    let mut c = w.chars();
    c.next().is_some_and(char::is_uppercase) && c.clone().count() >= 2 && c.all(char::is_lowercase)
}

fn is_number(w: &str) -> bool {
    !w.is_empty() && w.chars().all(|c| c.is_ascii_digit())
}

const WEEKDAYS: &[&str] = &[
    "mandag", "tirsdag", "onsdag", "torsdag", "fredag", "lørdag", "søndag", // Bokmål
    "måndag", "tysdag", "laurdag", "sundag", // Nynorsk
];

/// Endings a weekday takes (`mandagen`, `mandager`, `mandagens`, Nynorsk `måndagane`).
const WEEKDAY_ENDINGS: &[&str] = &["", "en", "er", "ene", "s", "ens", "ar", "ane"];

const MONTHS: &[&str] = &["januar", "februar", "mars", "april", "mai", "juni", "juli", "august", "september", "oktober", "november", "desember"];

/// Months that are also names (`Mai`, `August`, `Juni`, `Juli`) or a planet (`Mars`).
const NAME_MONTHS: &[&str] = &["mai", "august", "mars", "juni", "juli"];

const CURRENCIES: &[&str] = &["krone", "kroner", "kronen", "kronene", "dollar", "dollaren", "dollarene", "euro", "euroen", "pund", "pundet"];

fn is_weekday(lower: &str) -> bool {
    WEEKDAYS.iter().any(|d| lower.strip_prefix(d).is_some_and(|rest| WEEKDAY_ENDINGS.contains(&rest)))
}

fn is_month(lower: &str) -> bool {
    MONTHS.iter().any(|m| lower == *m || lower.strip_suffix('s') == Some(m))
}

/// Could the word after `gap` start a sentence, a quotation, a list item or a heading? Any
/// sentence mark, colon, quote, dash, bracket or line break before it counts: the quiet side.
fn may_start_sentence(gap: &str) -> bool {
    gap.chars().any(|c| matches!(c, '.' | '!' | '?' | ':' | ';' | '«' | '»' | '"' | '“' | '”' | '–' | '—' | '(' | '[' | '\n' | '\r' | '\t' | '•'))
}

/// `Mandag`, `Januar`, `Kroner` mid-sentence.
fn lower_case_names(text: &str, ws: &[(usize, usize)], v: Variety, lang: ProofLang, out: &mut Vec<Issue>) {
    for (k, (a, b)) in ws.iter().enumerate() {
        let Some(w) = text.get(*a..*b) else { continue };
        if !initial_capital(w) {
            continue;
        }
        let Some(prev) = k.checked_sub(1).and_then(|p| ws.get(p)) else { continue };
        let Some(gap) = text.get(prev.1..*a) else { continue };
        // `3. Mai`, `200 Kroner`: after a number, a period ends the date, not a sentence.
        // Before a period the number must be a day (`3. Mai`); a year there ends a sentence
        // (`i 2024. Januar var kald`).
        let number = text.get(prev.0..prev.1).filter(|n| is_number(n));
        // A weekday after `nummer 3. Mandag` starts a sentence: only a month follows a date's period.
        let month_follows = is_month(&w.to_lowercase());
        let after_number = number.is_some_and(|n| match gap {
            " " | "\u{A0}" => true,
            ". " | ".\u{A0}" => month_follows && n.len() <= 2 && n.parse::<u8>().is_ok_and(|d| (1..=31).contains(&d)),
            _ => false,
        });
        // `Mandag - Fredag`: a spaced hyphen is a range or a dash, like the en dash.
        if gap.is_empty() || gap.trim() == "-" || (!after_number && may_start_sentence(gap)) {
            continue;
        }
        // `/wiki/Mandag`, `Rapport_Januar`, `C:\Januar\ark`: joined to the word before it by a
        // separator, so part of a path or a file name.
        if !gap.contains(char::is_whitespace) {
            continue;
        }
        let lower = w.to_lowercase();
        let flag = if is_weekday(&lower) {
            true
        } else if is_month(&lower) {
            !(NAME_MONTHS.contains(&lower.as_str()) || lower.strip_suffix('s').is_some_and(|m| NAME_MONTHS.contains(&m))) || after_number
        } else {
            CURRENCIES.contains(&lower.as_str()) && after_number && !gap.contains('.')
        };
        // `Mandag@firma.no`: a word inside an address is part of it.
        if flag && !crate::enclosing_token(text, *a, *b).2 && !in_name(text, *a, *b) {
            let message = say(v, "Liten forbokstav i navn på dager, måneder og valutaer", "Liten forbokstav i namn på dagar, månader og valutaer");
            out.push(issue(*a, *b, message, vec![lower], lang));
        }
    }
}

/// Is the word at `a..b` part of a file name, path, hashtag or bare domain (`idag.txt`,
/// `notater_idag.docx`, `/home/ola/idag/`, `#idag`, `idag.no`)? A separator joins it, with no
/// space, to what stands before or after it; a sentence-final `idag.` before a space is no name.
pub(super) fn in_name(text: &str, a: usize, b: usize) -> bool {
    let joiner = |c: char| matches!(c, '_' | '/' | '\\' | '#');
    let before = text.get(..a).and_then(|t| t.chars().next_back());
    let mut after = text.get(b..).unwrap_or("").chars();
    let first_after = after.next();
    let dot_after = first_after == Some('.') && after.next().is_some_and(char::is_alphanumeric);
    before.is_some_and(joiner) || first_after.is_some_and(joiner) || dot_after
}

/// `17 mai` without the period after the day.
fn dates(text: &str, ws: &[(usize, usize)], v: Variety, lang: ProofLang, out: &mut Vec<Issue>) {
    for pair in ws.windows(2) {
        let [(a0, b0), (a1, b1)] = pair else { continue };
        let (Some(day), Some(gap), Some(month)) = (text.get(*a0..*b0), text.get(*b0..*a1), text.get(*a1..*b1)) else { continue };
        let before = text.get(..*a0).and_then(|t| t.chars().next_back());
        if !is_number(day) || day.len() > 2 || !matches!(gap, " " | "\u{A0}") || !MONTHS.contains(&month) {
            continue;
        }
        if !before.is_none_or(|c| c.is_whitespace() || c == '(') || !day.parse::<u8>().is_ok_and(|d| (1..=31).contains(&d)) {
            continue;
        }
        let message = say(v, "Punktum etter dagen i en dato", "Punktum etter dagen i ein dato");
        out.push(issue(*a0, *b1, message, vec![format!("{day}.{gap}{month}")], lang));
    }
}

/// Fixed expressions written as one word that are written apart, in both varieties unless
/// marked.
const WRITE_APART: &[(&str, &str)] = &[
    ("idag", "i dag"),
    ("igår", "i går"),
    ("ikveld", "i kveld"),
    ("inatt", "i natt"),
    ("iår", "i år"),
    ("ifjor", "i fjor"),
    ("igang", "i gang"),
    ("istand", "i stand"),
    ("iorden", "i orden"),
    ("itide", "i tide"),
    ("iløpet", "i løpet"),
    ("iforhold", "i forhold"),
    ("iallefall", "i alle fall"),
    ("påny", "på ny"),
    ("tilslutt", "til slutt"),
    ("tilsist", "til sist"),
];

/// [`WRITE_APART`] entries of one variety only.
const WRITE_APART_NB: &[(&str, &str)] = &[
    ("imorgen", "i morgen"),
    ("etterhvert", "etter hvert"),
    ("ihvertfall", "i hvert fall"),
    ("påforhånd", "på forhånd"),
    ("avgårde", "av gårde"),
    ("utifra", "ut fra"),
    ("imellomtiden", "i mellomtiden"),
    ("istykker", "i stykker"),
    ("avsted", "av sted"),
];
const WRITE_APART_NN: &[(&str, &str)] = &[
    ("avstad", "av stad"),
    ("imorgon", "i morgon"),
    ("etterkvart", "etter kvart"),
    ("etterhvert", "etter kvart"),
    ("ikvartfall", "i kvart fall"),
    ("ihvertfall", "i kvart fall"),
    ("påførehand", "på førehand"),
    ("påforhånd", "på førehand"),
    ("avgarde", "av garde"),
    ("avgårde", "av garde"),
    ("utifrå", "ut frå"),
    ("utifra", "ut frå"),
];

/// Words before Nynorsk `utifrå` that make it the adjective or the adverb, "outstanding",
/// "exceedingly" (`ei utifrå bragd`, `Ho er utifrå flink`): an article, a form of `vere` or
/// `bli`, or a word of degree. Only the preposition is written apart (`ut frå det han sa`).
const BEFORE_ADJECTIVE_UTIFRAA: &[&str] = &[
    "ein", "ei", "eit", "er", "var", "vere", "vera", "vore", "vorte", "blir", "bli", "blei", "vart", "vert", "verte", "verta", "så", "so", "reint",
    "heilt", "svært",
];

/// Two words that are one: `i mot` is always `imot`.
const WRITE_TOGETHER: &[(&str, &str, &str)] = &[
    ("i", "mot", "imot"),
    ("i", "gjen", "igjen"),
    ("i", "hjel", "ihjel"),
    ("i", "gjennom", "igjennom"),
    ("til", "bake", "tilbake"),
    ("under", "veis", "underveis"),
    ("noen", "lunde", "noenlunde"),
];

fn fixed_expressions(text: &str, ws: &[(usize, usize)], v: Variety, lang: ProofLang, out: &mut Vec<Issue>) {
    let own = match v {
        Variety::Bokmal => WRITE_APART_NB,
        Variety::Nynorsk => WRITE_APART_NN,
    };
    // The enclosing token's range and address classification, shared by the words inside it.
    let mut token = (0, 0, false);
    for (k, (a, b)) in ws.iter().enumerate() {
        let Some(w) = text.get(*a..*b) else { continue };
        let lower = w.to_lowercase();
        if w.chars().skip(1).any(char::is_uppercase) {
            continue;
        }
        if lower == "utifrå" && utifraa_is_adjective(text, ws, k) {
            continue;
        }
        if let Some((_, fixed)) = WRITE_APART.iter().chain(own).find(|(wrong, _)| *wrong == lower) {
            // `https://idag.no`, `idag@example.no`: a word inside an address is part of it.
            if *a < token.0 || *b > token.1 {
                token = crate::enclosing_token(text, *a, *b);
            }
            if token.2 || in_name(text, *a, *b) {
                continue;
            }
            let fixed = same_case(w, fixed);
            let message = say(v, &format!("Skrives atskilt: «{fixed}»"), &format!("Skrivast åtskilt: «{fixed}»"));
            out.push(issue(*a, *b, message, vec![fixed], lang));
        }
    }
    for pair in ws.windows(2) {
        let [(a0, b0), (a1, b1)] = pair else { continue };
        let (Some(w0), Some(gap), Some(w1)) = (text.get(*a0..*b0), text.get(*b0..*a1), text.get(*a1..*b1)) else { continue };
        if gap != " " || w1.chars().any(char::is_uppercase) || w0.chars().skip(1).any(char::is_uppercase) {
            continue;
        }
        let lower0 = w0.to_lowercase();
        if let Some((_, _, fixed)) = WRITE_TOGETHER.iter().find(|(x, y, _)| *x == lower0 && *y == w1) {
            // A pair spans a space, so the cached token must hold both ends (`idag/i mot@x.no`:
            // `idag/i` is no address, but `i mot` reaches into one).
            if *a0 < token.0 || *b1 > token.1 {
                token = crate::enclosing_token(text, *a0, *b1);
            }
            if token.2 || in_name(text, *a0, *b1) {
                continue;
            }
            let fixed = same_case(w0, fixed);
            let message = say(v, &format!("Skrives i ett ord: «{fixed}»"), &format!("Skrivast i eitt ord: «{fixed}»"));
            out.push(issue(*a0, *b1, message, vec![fixed], lang));
        }
    }
}

/// Is Nynorsk `utifrå` at `ws[k]` the adjective or the adverb ([`BEFORE_ADJECTIVE_UTIFRAA`])
/// rather than the preposition: after one of those words in the same sentence, or ending it
/// (`Ho var heilt utifrå.`)?
fn utifraa_is_adjective(text: &str, ws: &[(usize, usize)], k: usize) -> bool {
    let Some((a, b)) = ws.get(k) else { return false };
    let before = k
        .checked_sub(1)
        .and_then(|p| ws.get(p))
        .filter(|(_, e)| text.get(*e..*a).is_some_and(|g| g.chars().all(char::is_whitespace)))
        .and_then(|(s, e)| text.get(*s..*e));
    let ends = text.get(*b..).and_then(|t| t.chars().next()).is_none_or(|c| matches!(c, '.' | '!' | '?' | ',' | ';' | ':'));
    ends || before.is_some_and(|w| BEFORE_ADJECTIVE_UTIFRAA.contains(&w.to_lowercase().as_str()))
}

/// Abbreviations written with spaces or extra periods, and their standard form, in both
/// varieties unless marked. Compared ignoring the case of the first letter only.
const ABBREVIATION_FORMS: &[(&str, &str)] = &[
    ("m. m.", "m.m."),
    ("o. l.", "o.l."),
    ("e. l.", "e.l."),
    ("t. o. m.", "t.o.m."),
    ("f. o. m.", "f.o.m."),
    ("m. fl.", "m.fl."),
    ("d. v. s.", "dvs."),
    ("d.v.s.", "dvs."),
    ("p. g. a.", "pga."),
    ("p.g.a.", "pga."),
];
const ABBREVIATION_FORMS_NB: &[(&str, &str)] = &[("f. eks.", "f.eks."), ("bl. a.", "bl.a."), ("o. s. v.", "osv."), ("o.s.v.", "osv.")];
const ABBREVIATION_FORMS_NN: &[(&str, &str)] = &[("t. d.", "t.d."), ("m. a.", "m.a."), ("o. s. b.", "osb."), ("o.s.b.", "osb.")];

/// Abbreviations that end in a preposition, and that preposition (`pga.` is `på grunn av`).
const HOLDS_PREPOSITION: &[(&str, &str)] = &[("pga", "av"), ("vha", "av")];
const HOLDS_PREPOSITION_NB: &[(&str, &str)] = &[("mht", "til"), ("iht", "til"), ("ifm", "med")];

fn abbreviations(text: &str, ws: &[(usize, usize)], v: Variety, lang: ProofLang, out: &mut Vec<Issue>) {
    let own = match v {
        Variety::Bokmal => ABBREVIATION_FORMS_NB,
        Variety::Nynorsk => ABBREVIATION_FORMS_NN,
    };
    // The enclosing token's range and address classification (`p.g.a.+tag@example.no`).
    let mut token = (0, 0, false);
    let mut prev: Option<char> = None;
    for (i, c) in text.char_indices() {
        let boundary = prev.is_none_or(|p| p.is_whitespace() || matches!(p, '(' | '[' | '«' | '"' | '“'));
        prev = Some(c);
        if !boundary || !c.is_ascii_alphabetic() {
            continue;
        }
        for (wrong, fixed) in ABBREVIATION_FORMS.iter().chain(own) {
            let Some(found) = text.get(i..i + wrong.len()) else { continue };
            let ends = text.get(i + wrong.len()..).and_then(|t| t.chars().next()).is_none_or(|n| !n.is_alphanumeric());
            // Lower case, or a capital first letter only: `E. L. James` is a name's initials.
            if found.eq_ignore_ascii_case(wrong) && !found.chars().skip(1).any(|c| c.is_ascii_uppercase()) && ends {
                // An abbreviation inside an address is part of it.
                if i < token.0 || i + wrong.len() > token.1 {
                    token = crate::enclosing_token(text, i, i + wrong.len());
                }
                if token.2 {
                    break;
                }
                let fixed = same_case(found, fixed);
                let message = say(v, &format!("Forkortelsen skrives «{fixed}»"), &format!("Forkortinga skrivast «{fixed}»"));
                out.push(issue(i, i + wrong.len(), message, vec![fixed], lang));
                break;
            }
        }
    }
    let own = match v {
        Variety::Bokmal => HOLDS_PREPOSITION_NB,
        Variety::Nynorsk => &[],
    };
    for pair in ws.windows(2) {
        let [(a0, b0), (a1, b1)] = pair else { continue };
        let (Some(w0), Some(gap), Some(w1)) = (text.get(*a0..*b0), text.get(*b0..*a1), text.get(*a1..*b1)) else { continue };
        let lower0 = w0.to_lowercase();
        let Some((_, prep)) = HOLDS_PREPOSITION.iter().chain(own).find(|(abbr, _)| *abbr == lower0) else { continue };
        if (gap == " " || gap == ". ") && w1 == *prep {
            if *a0 < token.0 || *b1 > token.1 {
                token = crate::enclosing_token(text, *a0, *b1);
            }
            if token.2 {
                continue;
            }
            let message = say(v, &format!("«{prep}» står allerede i «{w0}.»"), &format!("«{prep}» står alt i «{w0}.»"));
            out.push(issue(*a0, *b1, message, vec![format!("{w0}.")], lang));
        }
    }
}

/// English contractions that look like a genitive with an apostrophe.
const CONTRACTIONS: &[&str] = &["it", "let", "that", "what", "he", "she", "there", "here", "who", "where", "how", "one"];

/// `Ola's` → `Olas`; `Hans's` → `Hans'`.
/// English-style names that keep the apostrophe (`Wendy's`).
const ENGLISH_BRANDS: &[&str] = &[
    "wendy", "domino", "levi", "kellogg", "women", "men", "children", "people", "mcdonald", "denny", "hardee", "arby", "carl", "sbarro", "trader",
    "moody", "poor", "lloyd", "sotheby", "jerry", "macy", "dunkin",
];

fn genitive_apostrophes(text: &str, ws: &[(usize, usize)], v: Variety, lang: ProofLang, out: &mut Vec<Issue>) {
    // The enclosing token's range and address classification (`ola's@example.no`).
    let mut token = (0, 0, false);
    for (i, (a, b)) in ws.iter().enumerate() {
        let Some(w) = text.get(*a..*b) else { continue };
        let Some(stem) = w.strip_suffix("'s").or_else(|| w.strip_suffix("’s")) else { continue };
        let apostrophe = if w.ends_with("’s") { "’" } else { "'" };
        if stem.chars().count() < 2 || !stem.chars().all(char::is_alphabetic) {
            continue;
        }
        // Capitals only (`NRK's`), an inner capital (`McDonald's`), an English contraction.
        if stem.chars().skip(1).any(char::is_uppercase)
            || CONTRACTIONS.contains(&stem.to_lowercase().as_str())
            || ENGLISH_BRANDS.contains(&stem.to_lowercase().as_str())
            // `Patrick's Day`, `Valentine's Day`: an English name with a capitalized noun after it.
            || ws.get(i + 1).and_then(|(c, _)| text.get(*c..)).and_then(|t| t.chars().next()).is_some_and(char::is_uppercase)
        {
            continue;
        }
        // A word inside an address is part of it.
        if *a < token.0 || *b > token.1 {
            token = crate::enclosing_token(text, *a, *b);
        }
        if token.2 {
            continue;
        }
        let (fixed, message) = if stem.ends_with(['s', 'x', 'z']) {
            let fixed = format!("{stem}{apostrophe}");
            let m = say(
                v,
                &format!("Etter s, x og z får genitiv bare apostrof: «{fixed}»"),
                &format!("Etter s, x og z får genitiv berre apostrof: «{fixed}»"),
            );
            (fixed, m)
        } else {
            let fixed = format!("{stem}s");
            (fixed.clone(), say(v, &format!("Genitiv skrives uten apostrof: «{fixed}»"), &format!("Genitiv skrivast utan apostrof: «{fixed}»")))
        };
        out.push(issue(*a, *b, message, vec![fixed], lang));
    }
}

/// Words before `men` that make it the noun (a lasting injury or defect: `et varig men`), not the
/// conjunction (`but`): no comma wanted there. A closed list, since most words before `men` are
/// the end of the first clause, not one of these.
const BEFORE_NOUN_MEN: &[&str] = &["et", "eit", "noe", "noko", "slikt", "sånt", "varig", "stort", "mitt", "sitt", "ditt", "hvilket", "kva"];

/// Words that make `men` the noun only when it ends the phrase (`uten varige men.`, `ingen men av
/// det`): before a clause they end the first one (`det var mange men få kom`). Prepositions count
/// the same way ([`PREPOSITIONS`]: `han ble med men gikk`). `det` too: `det men av ulykken` is the
/// noun, `Jeg vet det men sier ingenting` joins two clauses.
const BEFORE_NOUN_MEN_AT_END: &[&str] = &["det", "varige", "store", "alvorlige", "små", "ingen", "mange", "flere", "fleire", "eller", "og"];

/// `men` (`but`) always takes a comma before it, unless it starts the sentence.
fn comma_before_men(text: &str, ws: &[(usize, usize)], v: Variety, lang: ProofLang, out: &mut Vec<Issue>) {
    for (k, pair) in ws.windows(2).enumerate() {
        let [(a0, b0), (a1, b1)] = pair else { continue };
        let (Some(w0), Some(gap), Some(w1)) = (text.get(*a0..*b0), text.get(*b0..*a1), text.get(*a1..*b1)) else { continue };
        let lower0 = w0.to_lowercase();
        if w1 != "men" || gap != " " || BEFORE_NOUN_MEN.contains(&lower0.as_str()) {
            continue;
        }
        let after = text.get(*b1..).unwrap_or("").trim_start_matches(' ');
        // `mye om og men`, `ingen hvis eller men`: the idiom has `og`/`eller` between `om`/`hvis` and `men`.
        let word_before = |back: usize| k.checked_sub(back).and_then(|p| ws.get(p)).and_then(|(s, e)| text.get(*s..*e));
        if matches!(lower0.as_str(), "og" | "eller") && word_before(1).is_some_and(|b| b.eq_ignore_ascii_case("om") || b.eq_ignore_ascii_case("hvis"))
        {
            continue;
        }
        let ends = after.chars().next().is_none_or(|c| matches!(c, '.' | ',' | ';' | ':' | '!' | '?' | ')' | '»' | '”' | '"'));
        // A conjunction `men` starts a clause, so `men` right before the end of the phrase is the
        // noun (`livslange men.`, `psykiske men etter ulykken`).
        if ends {
            continue;
        }
        let phrase_ends = after.starts_with("av ") || after.starts_with("etter ");
        if phrase_ends && (BEFORE_NOUN_MEN_AT_END.contains(&lower0.as_str()) || PREPOSITIONS.contains(&lower0.as_str()) || lower0.ends_with('e')) {
            continue;
        }
        let message = say(v, "Komma foran «men»", "Komma framfor «men»");
        out.push(issue(*a0, *b0, message, vec![format!("{w0},")], lang));
    }
}

/// Prepositions that are never conjunctions (unlike `for`, `til`, `om`, `etter`, `før`), Bokmål
/// and Nynorsk spellings together (`uten`/`utan`, `fra`/`frå`).
const PREPOSITIONS: &[&str] = &[
    "med", "hos", "mot", "uten", "utan", "blant", "rundt", "mellom", "ved", "bak", "foran", "av", "på", "i", "fra", "frå", "gjennom", "overfor",
    "bortsett",
];

/// Bokmål subject pronouns and their object form (`han` is accepted as both).
const OBJECT_FORMS: &[(&str, &str)] = &[("jeg", "meg"), ("du", "deg"), ("hun", "henne"), ("vi", "oss"), ("de", "dem")];

/// Nynorsk subject pronouns and their object form (`han`, `det` and `dei` are the same pronoun
/// both ways, so they take no entry here, and neither does `ho`, which Nynorsk also writes as the
/// object, `ho`/`henne`).
const OBJECT_FORMS_NN: &[(&str, &str)] = &[("eg", "meg"), ("du", "deg"), ("vi", "oss"), ("me", "oss"), ("de", "dykk")];

/// `med de.` → `med dem.`: the pronoun ends the phrase, so it can't be the subject of what follows.
fn object_after_preposition(text: &str, ws: &[(usize, usize)], v: Variety, lang: ProofLang, out: &mut Vec<Issue>) {
    let forms = match v {
        Variety::Bokmal => OBJECT_FORMS,
        Variety::Nynorsk => OBJECT_FORMS_NN,
    };
    for (k, pair) in ws.windows(2).enumerate() {
        let [(a0, b0), (a1, b1)] = pair else { continue };
        let (Some(w0), Some(gap), Some(w1)) = (text.get(*a0..*b0), text.get(*b0..*a1), text.get(*a1..*b1)) else { continue };
        let ends =
            text.get(*b1..).and_then(|t| t.chars().next()).is_none_or(|c| matches!(c, '.' | ',' | '!' | '?' | ';' | ':' | ')' | '»' | '”' | '"'));
        let lower0 = w0.to_lowercase();
        // `De` is the polite pronoun (object form `Dem`); other capitals are names or sentence starts.
        let pronoun = if v == Variety::Bokmal && w1 == "De" { "de" } else { w1 };
        let Some((_, object)) = forms.iter().find(|(s, _)| *s == pronoun) else { continue };
        if gap != " " || !ends || !PREPOSITIONS.contains(&lower0.as_str()) || (lower0 == "på" && pronoun == "du") {
            continue;
        }
        // `til og med de`: `med` belongs to the adverbial, and the pronoun keeps its own role.
        let word_back = |back: usize| k.checked_sub(back).and_then(|p| ws.get(p)).and_then(|(s, e)| text.get(*s..*e));
        if lower0 == "med"
            && word_back(1).is_some_and(|b| b.eq_ignore_ascii_case("og"))
            && word_back(2).is_some_and(|b| b.eq_ignore_ascii_case("til"))
        {
            continue;
        }
        let fixed = same_case(w1, object);
        // Same word, Bokmål and Nynorsk.
        out.push(issue(*a1, *b1, format!("Objektsform etter preposisjon: «{w0} {fixed}»"), vec![fixed], lang));
    }
}

/// Words of closed classes (prepositions, conjunctions, determiners, pronouns, common adverbs,
/// numerals, auxiliary and modal verbs) in Bokmål and Nynorsk. Next to one, two words are a
/// phrase as often as a compound (`en gang` and `engang`, `over alt` and `overalt`), so the
/// særskriving rule leaves them alone.
const FUNCTION_WORDS: &[&str] = &[
    // Prepositions and particles.
    "i",
    "på",
    "til",
    "fra",
    "frå",
    "med",
    "av",
    "om",
    "for",
    "over",
    "under",
    "etter",
    "før",
    "ved",
    "hos",
    "mot",
    "uten",
    "utan",
    "mellom",
    "gjennom",
    "blant",
    "bak",
    "foran",
    "framfor",
    "fremfor",
    "langs",
    "rundt",
    "innen",
    "innan",
    "siden",
    "sidan",
    "utenfor",
    "utanfor",
    "innenfor",
    "innanfor",
    "ut",
    "inn",
    "opp",
    "ned",
    "bort",
    "hjem",
    "heim",
    "fram",
    "frem",
    "tilbake",
    "unntatt",
    "per",
    "pr",
    "via",
    // Conjunctions and subjunctions.
    "og",
    "eller",
    "men",
    "at",
    "som",
    "når",
    "da",
    "då",
    "fordi",
    "hvis",
    "viss",
    "enn",
    "så",
    "både",
    "verken",
    "enten",
    "mens",
    "medan",
    // Determiners and pronouns.
    "en",
    "ei",
    "et",
    "eit",
    "ein",
    "den",
    "det",
    "de",
    "dei",
    "denne",
    "dette",
    "disse",
    "desse",
    "min",
    "mi",
    "mitt",
    "mine",
    "din",
    "di",
    "ditt",
    "dine",
    "sin",
    "si",
    "sitt",
    "sine",
    "hans",
    "hennes",
    "hennar",
    "vår",
    "vårt",
    "våre",
    "deres",
    "dykkar",
    "deira",
    "hver",
    "kvar",
    "hvert",
    "kvart",
    "alle",
    "all",
    "alt",
    "noen",
    "nokon",
    "noe",
    "noko",
    "ingen",
    "inga",
    "ingenting",
    "jeg",
    "eg",
    "du",
    "han",
    "hun",
    "ho",
    "vi",
    "me",
    "dere",
    "meg",
    "deg",
    "ham",
    "henne",
    "oss",
    "dem",
    "seg",
    "man",
    "hva",
    "kva",
    "hvem",
    "kven",
    "hvor",
    "hvorfor",
    "kvifor",
    "hvordan",
    "korleis",
    "hvilken",
    "hvilke",
    "selv",
    "sjølv",
    "samme",
    "same",
    "annen",
    "annan",
    "andre",
    "anna",
    "annet",
    "mange",
    "mye",
    "mykje",
    "flere",
    "fleire",
    "få",
    "lite",
    "litt",
    "begge",
    "slik",
    "sånn",
    "slike",
    // Adverbs.
    "ikke",
    "ikkje",
    "også",
    "bare",
    "berre",
    "ganske",
    "veldig",
    "svært",
    "nå",
    "no",
    "her",
    "der",
    "hit",
    "dit",
    "aldri",
    "alltid",
    "ofte",
    "igjen",
    "allerede",
    "altså",
    "kanskje",
    "nok",
    "jo",
    "vel",
    "enda",
    "ennå",
    "enno",
    "likevel",
    "først",
    "sist",
    "snart",
    "gjerne",
    "helst",
    "heller",
    "nesten",
    "omtrent",
    "mer",
    "meir",
    "mest",
    "mindre",
    "minst",
    "nettopp",
    "akkurat",
    "vekk",
    "borte",
    "hjemme",
    "heime",
    "ute",
    "inne",
    "oppe",
    "nede",
    "sammen",
    "saman",
    "alene",
    "åleine",
    "tidlig",
    "tidleg",
    "sent",
    "seint",
    "altfor",
    "overalt",
    // Numerals.
    "ett",
    "eitt",
    "to",
    "tre",
    "fire",
    "fem",
    "seks",
    "sju",
    "syv",
    "åtte",
    "ni",
    "ti",
    "elleve",
    "tolv",
    "tjue",
    "tyve",
    "hundre",
    "tusen",
    "første",
    "tredje",
    // Auxiliary and modal verbs.
    "er",
    "var",
    "vært",
    "være",
    "vere",
    "har",
    "hadde",
    "hatt",
    "ha",
    "blir",
    "ble",
    "vart",
    "blitt",
    "vorte",
    "bli",
    "kan",
    "kunne",
    "skal",
    "skulle",
    "vil",
    "ville",
    "må",
    "måtte",
    "bør",
    "burde",
    "får",
    "fikk",
    "fekk",
    "la",
    "lot",
    "gjør",
    "gjorde",
    "gjer",
];

/// Common adjectives that make a phrase with a noun as readily as a compound (`en stor mann`, a
/// tall man, and `en stormann`, a magnate; `fri tid` and `fritid`): the dictionary can't tell
/// which is meant, so these stay quiet.
const PHRASE_ADJECTIVES: &[&str] = &[
    "like",
    "ulike",
    "stor",
    "store",
    "stort",
    "liten",
    "lita",
    "lite",
    "små",
    "lang",
    "lange",
    "langt",
    "kort",
    "korte",
    "god",
    "gode",
    "godt",
    "fri",
    "frie",
    "fritt",
    "ny",
    "nye",
    "nytt",
    "gammel",
    "gamle",
    "gammelt",
    "gammal",
    "høy",
    "høye",
    "høyt",
    "høg",
    "låg",
    "lav",
    "lave",
    "rød",
    "raud",
    "hvit",
    "kvit",
    "svart",
    "grønn",
    "blå",
    "gul",
    "fin",
    "fine",
    "fint",
    "varm",
    "kald",
    "ung",
    "unge",
    "hel",
    "hele",
    "heile",
    "heilt",
    "halv",
    "halve",
    "full",
    "fulle",
    "tom",
    "ren",
    "rein",
    "åpen",
    "open",
    "sterk",
    "svak",
    "rik",
    "fattig",
    "tung",
    "lett",
    "rask",
    "sein",
    "sen",
    "ekte",
    "eldre",
    "yngre",
    "større",
    "beste",
    "bedre",
    "verste",
    "siste",
    "egen",
    "eigen",
    "eget",
    "eige",
    "egne",
    "eigne",
    "norsk",
    "engelsk",
    "privat",
    "offentlig",
    "offentleg",
    "lokal",
    "stille",
    "rett",
    "feil",
    "sann",
    "falsk",
    "dårlig",
    "dårleg",
    "vanlig",
    "vanleg",
    "mørk",
    "lys",
    "smal",
    "brei",
    "bred",
    "dyp",
    "djup",
    "flat",
    "glad",
    "sur",
    "søt",
    "salt",
    "våt",
    "tørr",
    "myk",
    "mjuk",
    "hard",
    "blank",
];

/// Words after which the next word may be an infinitive (`skal lese bok`, `å spise middag`), where
/// a listed compound (`lesebok`, `spisebord`) is no reason to join.
const BEFORE_INFINITIVE: &[&str] = &["å", "kan", "kunne", "skal", "skulle", "vil", "ville", "må", "måtte", "bør", "burde", "får", "la", "lot", "lar"];

/// Is `w` (before a noun) an adjective, by the inflected forms `d` knows: its plural `-e` after
/// an article (`en kjent mann`, `kjente`), a neuter `-t` of an adjective with a plural (`varmt
/// vann`, `varm`, `varme`), or a common adjective (`frisk luft`)? A noun's `-e` form is often a
/// word too (`fiske`), so the plain `-e` test needs the article.
fn is_inflected_adjective(w: &str, prev: Option<&str>, d: &AffixDict) -> bool {
    let after_article = prev.is_some_and(|p| matches!(p, "en" | "ei" | "et" | "ein" | "eit"));
    (after_article && d.check(&format!("{w}e")))
        || w.strip_suffix('t').is_some_and(|b| b.chars().count() >= 3 && d.check(b) && d.check(&format!("{b}e")))
        || COMMON_ADJECTIVES.contains(&w)
}

/// Common adjectives that often stand before a noun the dictionary also lists in a compound
/// (`frisk luft`, `friskluft`).
const COMMON_ADJECTIVES: &[&str] = &["frisk", "varm", "kald", "ren", "rein", "fersk", "tørr", "våt", "søt", "sur"];

/// Subject pronouns and adverbs that may stand between a modal and its infinitive (`skal vi gå`,
/// `må aldri drikke`).
const BETWEEN_MODAL_AND_INFINITIVE: &[&str] = &[
    "jeg", "eg", "du", "han", "hun", "ho", "vi", "me", "dere", "de", "dei", "man", "den", "det", "ikke", "ikkje", "aldri", "gjerne", "også", "òg",
    "alltid", "ofte", "bare", "berre", "nok", "vel", "kanskje", "heller", "snart",
];

/// Is the word at `k` an infinitive after `å` or a modal (`kan lese bok`), up to two pronouns or
/// adverbs back (`skal vi gå tur`, `må aldri drikke vann`)? Words joined by single spaces only.
fn infinitive_follows_modal(text: &str, ws: &[(usize, usize)], k: usize) -> bool {
    let mut i = k;
    for _ in 0..3 {
        let Some(p) = i.checked_sub(1) else { return false };
        let (Some(&(ps, pe)), Some(&(cs, _))) = (ws.get(p), ws.get(i)) else { return false };
        let (Some(word), Some(gap)) = (text.get(ps..pe), text.get(pe..cs)) else { return false };
        if gap != " " {
            return false;
        }
        let lower = word.to_lowercase();
        if BEFORE_INFINITIVE.contains(&lower.as_str()) {
            return true;
        }
        if !BETWEEN_MODAL_AND_INFINITIVE.contains(&lower.as_str()) {
            return false;
        }
        i = p;
    }
    false
}

/// `fot ball` → `fotball`: two words that the dictionary lists as one.
fn split_compounds(text: &str, ws: &[(usize, usize)], v: Variety, lang: ProofLang, d: &AffixDict, out: &mut Vec<Issue>) {
    if d.is_empty() {
        return;
    }
    for (k, pair) in ws.windows(2).enumerate() {
        let [(a0, b0), (a1, b1)] = pair else { continue };
        let (Some(w0), Some(gap), Some(w1)) = (text.get(*a0..*b0), text.get(*b0..*a1), text.get(*a1..*b1)) else { continue };
        if gap != " " || w1.chars().count() < 2 || !w1.chars().all(char::is_lowercase) || !w0.chars().all(char::is_alphabetic) {
            continue;
        }
        let before = k.checked_sub(1).and_then(|p| ws.get(p));
        let gap_before = before.and_then(|(_, e)| text.get(*e..*a0));
        // A capital is a name, except at the start of the text or a sentence.
        let sentence_start = gap_before.is_none_or(|g| g.contains(['.', '!', '?', '\n', ':']));
        if w0.chars().skip(1).any(char::is_uppercase) || (w0.chars().next().is_some_and(char::is_uppercase) && !sentence_start) {
            continue;
        }
        let lower0 = w0.to_lowercase();
        let prev = before.and_then(|(s, e)| text.get(*s..*e)).map(str::to_lowercase);
        if FUNCTION_WORDS.contains(&lower0.as_str())
            || FUNCTION_WORDS.contains(&w1)
            || PHRASE_ADJECTIVES.contains(&lower0.as_str())
            || infinitive_follows_modal(text, ws, k)
            || infinitive::is_short_infinitive(&lower0)
            || infinitive::is_verb_infinitive(&lower0, v, d)
            || is_inflected_adjective(&lower0, prev.as_deref(), d)
        {
            // The last: after an article a word with an inflected `-e` form is an adjective
            // (`en kjent mann`, not `kjentmann`).
            continue;
        }
        // A first part that is no word alone (`barne`) needs some length to be a part at all.
        if !d.check(w1) || (!d.check(&lower0) && lower0.chars().count() < 3) {
            continue;
        }
        let joined = format!("{lower0}{w1}");
        if !d.is_listed(&joined) {
            continue;
        }
        let fixed = same_case(w0, &joined);
        let message = say(v, &format!("Sammensatt ord skrives i ett: «{fixed}»"), &format!("Samansett ord skrivast i eitt: «{fixed}»"));
        out.push(issue(*a0, *b1, message, vec![fixed], lang));
    }
}

/// A space before punctuation, inside parentheses, or doubled.
fn spaces(text: &str, v: Variety, lang: ProofLang, out: &mut Vec<Issue>) {
    let before = say(v, "Mellomrom foran tegnsetting", "Mellomrom framfor teiknsetjing");
    for (i, c) in text.char_indices() {
        let rest = text.get(i + c.len_utf8()..).unwrap_or("");
        let mut it = rest.chars();
        let next = it.next();
        // `:(` is a sad face, not an opening parenthesis.
        let emoticon = text.get(..i).is_some_and(|t| t.ends_with([':', ';', '-']));
        if c == '(' && next == Some(' ') && !emoticon {
            out.push(issue(i, i + 2, say(v, "Mellomrom etter parentes", "Mellomrom etter parentes"), vec!["(".into()], lang));
            continue;
        }
        if c != ' ' {
            continue;
        }
        let Some(p) = next else { continue };
        let after = it.next();
        let prev = text.get(..i).and_then(|t| t.chars().next_back());
        // A score or ratio keeps its spaces (`3 : 1`).
        let ratio = p == ':' && prev.is_some_and(|c| c.is_ascii_digit()) && after == Some(' ') && it.next().is_some_and(|c| c.is_ascii_digit());
        let flag = !ratio
            && prev.is_some_and(|c| !c.is_whitespace())
            && match p {
                ',' => true,
                // `;)` and `;-)` are emoticons.
                // Also `;p`, `;*`, `;/` before a space or the end.
                ';' => {
                    let third = it.clone().next();
                    !(matches!(after, Some(')' | '(' | '-' | 'P' | 'D' | '*' | '/' | ']' | '3'))
                        || (matches!(after, Some('p' | 'd')) && third.is_none_or(char::is_whitespace)))
                }
                // ` ...` is an ellipsis, ` .5` a number, ` .no` a domain.
                '.' => after.is_none_or(char::is_whitespace),
                // ` :)`, ` :-)`, ` :D` are emoticons.
                ':' | '!' | '?' => after.is_none_or(|a| a.is_whitespace() || matches!(a, '"' | '”' | '»' | '!' | '?')),
                ')' => true,
                _ => false,
            };
        if flag {
            let message = if p == ')' { say(v, "Mellomrom foran parentes", "Mellomrom framfor parentes") } else { before.clone() };
            out.push(issue(i, i + 1 + p.len_utf8(), message, vec![p.to_string()], lang));
        }
    }
    for run in crate::space_runs(text) {
        out.push(issue(run.start, run.end, "Dobbelt mellomrom".into(), vec![" ".into()], lang));
    }
}

/// Words Norwegian repeats on purpose: answers, interjections and sounds (`ja ja`, `ho ho ho`, `mjau mjau`) and doubled colloquial words (`fint fint`), and
/// pronouns and adverbs that meet themselves in correct sentences (`det det handler om`, `den
/// den gjelder`, `der der`).
const ALLOWED_REPEATS: &[&str] = &[
    "ja", "nei", "jo", "så", "nå", "no", "ha", "he", "hei", "hå", "tja", "vel", "fort", "mer", "meir", "langt", "det", "den", "de", "dei", "der",
    "da", "bla", "stopp", "hallo", "hurra", "veldig", "mange", "lenge", "han", "hun", "vi", "du", "jeg", "eg", "me", "hipp", "takk", "ok", "okei",
    "oi", "bra", "greit", "men", "fy", "hopp", "joda", "bye", "som", "tusen", "lang", "sakte", "stor", "små", "ho", "hm", "hi", "uff", "au", "ta",
    "pip", "mjau", "vov", "nam", "natta", "fint", "litt", "kjære", "snill", "pen",
];

/// A subordinating word that opens a clause: with one a few words back, a repeated verb is the end
/// of that clause and the start of the main one (`Når han kommer kommer vi`), a missing comma
/// rather than a typed repeat.
const CLAUSE_OPENERS: &[&str] = &["når", "hvis", "dersom", "mens", "der", "fordi", "nå", "da", "etter", "før", "siden"];

/// Subject pronouns that follow the finite verb of a clause opened by another word (`kommer vi`,
/// `Nå leser jeg`).
const INVERTED_SUBJECTS: &[&str] = &["jeg", "eg", "du", "han", "hun", "ho", "den", "det", "vi", "me", "dere", "de", "dei", "man", "ein"];

/// Is `ws[k]` the verb that ends a subordinate clause, so that the main clause's verb may repeat it
/// (`Når barna leker | leker foreldrene også`)? A [`CLAUSE_OPENERS`] word two to four words back,
/// in the same sentence, with the clause's subject between it and `ws[k]`, and the sentence going
/// on after the repeat at `ws[k + 1]`.
///
/// Not when the word after the opener is a verb with a subject pronoun after it: then the opener is
/// an adverb in front of a main clause (`Nå leser jeg boka boka`), and neither when the opener is
/// right before the repeat (`etter middag middag`), with no subject between.
fn ends_subordinate_clause(text: &str, ws: &[(usize, usize)], k: usize) -> bool {
    let word = |j: usize| ws.get(j).and_then(|(s, e)| text.get(*s..*e)).map(str::to_lowercase);
    let joined = |j: usize| text.get(ws.get(j)?.1..ws.get(j + 1)?.0).map(|g| !g.is_empty() && g.chars().all(char::is_whitespace));
    // The main clause goes on after the repeat, with a word that isn't a preposition (`middag
    // middag med vennene`).
    let goes_on = joined(k + 1) == Some(true) && word(k + 2).is_some_and(|n| !PREPOSITIONS.contains(&n.as_str()));
    if !goes_on {
        return false;
    }
    (2..=4).any(|back| {
        let Some(p) = k.checked_sub(back) else { return false };
        if !word(p).is_some_and(|w| CLAUSE_OPENERS.contains(&w.as_str())) || (p..k).any(|j| joined(j) != Some(true)) {
            return false;
        }
        // `etter at han kom kom vi`: `at` belongs to the opener.
        let subject = if word(p + 1).as_deref() == Some("at") { p + 2 } else { p + 1 };
        let inverted = subject + 1 < k && word(subject + 1).is_some_and(|w| INVERTED_SUBJECTS.contains(&w.as_str()));
        subject < k && !inverted
    })
}

fn repeated_words(text: &str, ws: &[(usize, usize)], v: Variety, lang: ProofLang, out: &mut Vec<Issue>) {
    for (k, pair) in ws.windows(2).enumerate() {
        let [(a0, b0), (a1, b1)] = pair else { continue };
        let (Some(w0), Some(w1), Some(gap)) = (text.get(*a0..*b0), text.get(*a1..*b1), text.get(*b0..*a1)) else { continue };
        let lower = w0.to_lowercase();
        // A line break between the words is a new line (a label and its value), not a typo.
        if !gap.is_empty()
            && gap.chars().all(char::is_whitespace)
            && !gap.contains(['\n', '\r', '\u{b}', '\u{c}', '\u{2028}', '\u{2029}'])
            && w0.chars().all(char::is_alphabetic)
            && lower == w1.to_lowercase()
            && !ALLOWED_REPEATS.contains(&lower.as_str())
            // `Barna som leker leker ute`, `Det hun sa sa meg ingenting`: the verb that ends a
            // relative clause, after `som` or after `det`/`alt`/... and the clause's subject.
            && !text.get(..*a0).is_some_and(|t| {
                let mut back = t.split_whitespace().rev().map(str::to_lowercase);
                let (p1, p2) = (back.next(), back.next());
                p1.as_deref() == Some("som")
                    || p2.as_deref().is_some_and(|p| matches!(p, "det" | "den" | "alt" | "alle" | "hva" | "slik" | "noe" | "noko" | "som"))
            })
            // `Når han kommer kommer vi sammen`, `Når barna leker leker foreldrene også`: the verb
            // that ends a subordinate clause, then the main clause's own.
            && !ends_subordinate_clause(text, ws, k)
            // `Bora Bora`: a capitalized second word is a name.
            && !w1.chars().next().is_some_and(char::is_uppercase)
        {
            out.push(issue(*a0, *b1, say(v, &format!("Gjentatt ord: «{w1}»"), &format!("Gjenteke ord: «{w1}»")), vec![w0.to_string()], lang));
        }
    }
}

/// Words written with a final period after which a sentence goes on in lower case (the last
/// part of the abbreviation, lower case, without the period: `f.eks.` ends in `eks`).
const ABBREVIATIONS: &[&str] = &[
    "eks",
    "osv",
    "osb",
    "dvs",
    "ca",
    "kl",
    "nr",
    "pga",
    "jf",
    "jfr",
    "iflg",
    "ift",
    "mtp",
    "flg",
    "moh",
    "mob",
    "komm",
    "ps",
    "man",
    "tirs",
    "ons",
    "tors",
    "fre",
    "lør",
    "søn",
    "org",
    "ass",
    "fakt",
    "al",
    "vs",
    "mao",
    "obs",
    "adr",
    "etg",
    "ml",
    "dl",
    "cl",
    "kvm",
    "mm",
    "cm",
    "hr",
    "frk",
    "mva",
    "pt",
    "mar",
    "apr",
    "jun",
    "jul",
    "maks",
    "tidl",
    "omkr",
    "pst",
    "evt",
    "ev",
    "iht",
    "ifm",
    "mht",
    "vha",
    "inkl",
    "ekskl",
    "fl",
    "st",
    "adm",
    "dir",
    "dr",
    "prof",
    "red",
    "merk",
    "tlf",
    "avd",
    "pkt",
    "kap",
    "vedr",
    "hhv",
    "høvesvis",
    "pr",
    "sr",
    "jr",
    "fhv",
    "gl",
    "egl",
    "forts",
    "fig",
    "ill",
    "sml",
    "utg",
    "årg",
    "sek",
    "min",
    "mill",
    "mrd",
    "kr",
    "stk",
    "div",
    "etc",
    "ibid",
    "ff",
    "jan",
    "feb",
    "aug",
    "sep",
    "sept",
    "okt",
    "nov",
    "des",
    "bl",
    "pers",
    "co",
    "fam",
    "mv",
    "ofl",
    "mfl",
    "tilsv",
    "ang",
    "bet",
    "bm",
    "nn",
    "kfr",
    "ref",
    "resp",
    "sst",
    "dgl",
    "nyn",
    "mnd",
    "vol",
];

/// Speech verbs of a dialogue tag: after one, a `!` or `?` doesn't end the sentence (`Kommer du?
/// spurte hun`).
const SPEECH_VERBS: &[&str] = &[
    "sa",
    "sier",
    "seier",
    "spør",
    "roper",
    "ropar",
    "lurte",
    "mente",
    "undret",
    "ba",
    "smilte",
    "påpekte",
    "forklarte",
    "gråt",
    "ler",
    "spurte",
    "svarte",
    "ropte",
    "hvisket",
    "kviskra",
    "mumlet",
    "sukket",
    "lo",
    "skrek",
    "fortsatte",
    "la",
    "tenkte",
    "spurde",
    "svara",
    "ropa",
    "sukka",
    "heldt",
    "utbrøt",
];

/// Is `prev`, before a period, an abbreviation, an initial, a number or a Roman numeral?
fn abbreviation_or_number(prev: &str) -> bool {
    prev.chars().count() <= 1
        || prev.chars().any(|c| c.is_ascii_digit())
        || prev.chars().all(|c| matches!(c, 'I' | 'V' | 'X' | 'L' | 'C' | 'D' | 'M'))
        || ABBREVIATIONS.contains(&prev.to_lowercase().as_str())
        // A short word with no vowel (`kst`, `stv`, `mnd`) is an abbreviation.
        || (prev.chars().count() <= 4 && prev.chars().all(char::is_lowercase) && !prev.chars().any(|c| "aeiouyæøå".contains(c)))
}

/// Does `gap`, between `prev` and `next`, end a sentence? A `.` `!` or `?` then a space, not an
/// ellipsis, not after an abbreviation or a number; for `!` and `?`, not before a closing quote,
/// not before a speech verb, and never in a dialogue line (opening with a dash).
fn ends_sentence(gap: &str, prev: &str, next: &str, dialogue: bool) -> bool {
    let closing = ['"', '”', '’', '\'', ')', '»', ']'];
    let t = gap.trim_start_matches(|c: char| closing.contains(&c));
    let Some(end) = t.chars().next() else { return false };
    if !matches!(end, '.' | '!' | '?') || t.starts_with("..") || t.contains('…') {
        return false;
    }
    if end == '.' && abbreviation_or_number(prev) {
        return false;
    }
    // `«Vi går.» sa han`: a period inside the quote before a speech verb is the quote's end.
    if end == '.' && SPEECH_VERBS.contains(&next) && t.trim_start_matches('.').starts_with(closing) {
        return false;
    }
    let exclamation = end != '.';
    if exclamation && (dialogue || SPEECH_VERBS.contains(&next)) {
        return false;
    }
    let rest = t.trim_start_matches(['.', '!', '?']);
    if exclamation && rest.starts_with(closing) {
        return false;
    }
    let rest = rest.trim_start_matches(|c: char| closing.contains(&c));
    rest.starts_with(char::is_whitespace) && rest.chars().all(|c| c.is_whitespace() || matches!(c, '"' | '“' | '«' | '(' | '[' | '—' | '–'))
}

fn sentence_capitals(text: &str, ws: &[(usize, usize)], v: Variety, lang: ProofLang, capital_first: bool, out: &mut Vec<Issue>) {
    // The text's first word starts a sentence, unless the caller says it doesn't (a list item).
    // A word with a capital inside (`iPhone`, `eBay`) is a name written that way.
    if capital_first
        && let Some(&(a, b)) = ws.first()
        && let (Some(before), Some(w)) = (text.get(..a), text.get(a..b))
        && before.chars().all(|c| c.is_whitespace() || matches!(c, '"' | '“' | '«' | '(' | '['))
        && w.chars().all(|c| c.is_alphabetic() || matches!(c, '\'' | '’' | '-'))
        && w.chars().next().is_some_and(char::is_lowercase)
        && !w.chars().skip(1).any(char::is_uppercase)
        // `www.nrk.no`, `e-post@firma.no`: an address keeps its case.
        && !crate::enclosing_token(text, a, b).2
    {
        let message = say(v, "Stor forbokstav i starten av setningen", "Stor forbokstav i starten av setninga");
        out.push(issue(a, b, message, vec![capitalized(w)], lang));
    }
    let dialogue = text.trim_start().starts_with(['—', '–', '-']);
    for pair in ws.windows(2) {
        let [(a0, b0), (a1, b1)] = pair else { continue };
        let (Some(prev), Some(gap), Some(w)) = (text.get(*a0..*b0), text.get(*b0..*a1), text.get(*a1..*b1)) else { continue };
        let word_like = w.chars().all(|c| c.is_alphabetic() || matches!(c, '\'' | '’' | '-'));
        // `www.nrk.no`, `e-post@firma.no`: no space after the period, so never a sentence end.
        let inner_capital = w.chars().skip(1).any(char::is_uppercase);
        if word_like
            && !inner_capital
            && w.chars().next().is_some_and(char::is_lowercase)
            && ends_sentence(gap, prev, w, dialogue)
            && !crate::enclosing_token(text, *a1, *b1).2
            // `a) Beregn arealet. b) Beregn omkretsen.`: a list label is no sentence start.
            && !(w.chars().count() <= 3 && text.get(*b1..).is_some_and(|t| t.starts_with(')')))
        {
            let message = say(v, "Stor forbokstav i starten av setningen", "Stor forbokstav i starten av setninga");
            out.push(issue(*a1, *b1, message, vec![capitalized(w)], lang));
        }
    }
}

/// Grammar issues in a paragraph of Norwegian text (`nb` or `nn` locale), in order; none for any
/// other language. Every issue carries `lang`.
pub fn check_in(text: &str, lang: ProofLang, capital_first: bool) -> Vec<Issue> {
    let Some(locale) = lang.pack_locale().filter(|_| super::variety(lang).is_some()) else { return Vec::new() };
    check_in_with(text, lang, &crate::pack_lang::dictionary(locale), capital_first)
}

/// [`check_in`] with the dictionary `d` for the rules that look words up (særskriving), instead
/// of the installed pack's.
pub fn check_in_with(text: &str, lang: ProofLang, d: &AffixDict, capital_first: bool) -> Vec<Issue> {
    let Some(v) = super::variety(lang) else { return Vec::new() };
    let ws = words(text);
    let mut out = Vec::new();
    lower_case_names(text, &ws, v, lang, &mut out);
    dates(text, &ws, v, lang, &mut out);
    fixed_expressions(text, &ws, v, lang, &mut out);
    abbreviations(text, &ws, v, lang, &mut out);
    genitive_apostrophes(text, &ws, v, lang, &mut out);
    infinitive::check(text, &ws, v, lang, d, &mut out);
    agreement::check(text, &ws, v, lang, d, &mut out);
    object_after_preposition(text, &ws, v, lang, &mut out);
    comma_before_men(text, &ws, v, lang, &mut out);
    word_order::check(text, &ws, v, lang, &mut out);
    split_compounds(text, &ws, v, lang, d, &mut out);
    spaces(text, v, lang, &mut out);
    repeated_words(text, &ws, v, lang, &mut out);
    sentence_capitals(text, &ws, v, lang, capital_first, &mut out);
    out.sort_by_key(|i| (i.start, i.end));
    out
}

mod agreement;
mod infinitive;
#[cfg(test)]
mod test_dict;
#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
mod word_order;
