//! Rule-based writing checks across English, Portuguese, and Spanish:
//! balanced delimiters and quotation marks, bracket/punctuation spacing,
//! conservative contextual paronyms and homophones, and selected redundancies.
//!
//! All checks operate directly on `&str` and [`ProofLang`] with conservative
//! guards so numbers, URLs, contractions, measurements, emoticons, list
//! markers, and inline code stay quiet.
//!
//! References (clean-room compilation from standard public grammar, orthography,
//! and style manuals — no copyleft rule sets):
//! - English: *Merriam-Webster's Dictionary of English Usage*, *Chicago Manual of
//!   Style*, *Garner's Modern English Usage*, and Strunk & White, *The Elements
//!   of Style* (paronyms/homophones such as there/their, its/it's, than/then,
//!   affect/effect, and wordy phrases).
//! - Portuguese: *Acordo Ortográfico da Língua Portuguesa (1990)*, *VOLP*
//!   (Academia Brasileira de Letras), Evanildo Bechara (*Moderna Gramática
//!   Portuguesa*), and Celso Cunha & Lindley Cintra (*Nova Gramática do
//!   Português Contemporâneo*).
//! - Spanish: *Real Academia Española (RAE)* & *ASALE* (*Ortografía de la
//!   lengua española*, *Diccionario panhispánico de dudas*) and *FundéuRAE*.

use std::ops::Range;

use crate::{Issue, IssueKind, ProofLang};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LangGroup {
    En,
    Pt,
    Es,
}

fn lang_group(lang: ProofLang) -> Option<LangGroup> {
    if lang.is_english() {
        Some(LangGroup::En)
    } else if lang == ProofLang::Pt || lang.built_in() == ProofLang::Pt {
        Some(LangGroup::Pt)
    } else if matches!(lang, ProofLang::Es | ProofLang::EsMx | ProofLang::Es419 | ProofLang::EsUy) {
        Some(LangGroup::Es)
    } else {
        None
    }
}

struct ContextualPattern {
    needle: &'static str,
    target_sub: &'static str,
    replacement: &'static str,
    message: &'static str,
}

const EN_PATTERNS: &[ContextualPattern] = &[
    ContextualPattern {
        needle: "their is",
        target_sub: "their",
        replacement: "there",
        message: "Use \"there\" as the existential pronoun before \"is\".",
    },
    ContextualPattern {
        needle: "their are",
        target_sub: "their",
        replacement: "there",
        message: "Use \"there\" as the existential pronoun before \"are\".",
    },
    ContextualPattern {
        needle: "their was",
        target_sub: "their",
        replacement: "there",
        message: "Use \"there\" as the existential pronoun before \"was\".",
    },
    ContextualPattern {
        needle: "their were",
        target_sub: "their",
        replacement: "there",
        message: "Use \"there\" as the existential pronoun before \"were\".",
    },
    ContextualPattern { needle: "there own", target_sub: "there", replacement: "their", message: "Use possessive \"their\" before \"own\"." },
    ContextualPattern { needle: "there house", target_sub: "there", replacement: "their", message: "Use possessive \"their\" before \"house\"." },
    ContextualPattern { needle: "there team", target_sub: "there", replacement: "their", message: "Use possessive \"their\" before \"team\"." },
    ContextualPattern { needle: "you're name", target_sub: "you're", replacement: "your", message: "Use possessive \"your\" before \"name\"." },
    ContextualPattern { needle: "you're team", target_sub: "you're", replacement: "your", message: "Use possessive \"your\" before \"team\"." },
    ContextualPattern {
        needle: "it's own",
        target_sub: "it's",
        replacement: "its",
        message: "Use possessive \"its\" (without apostrophe) before \"own\".",
    },
    ContextualPattern {
        needle: "its been",
        target_sub: "its",
        replacement: "it's",
        message: "Use contraction \"it's\" (\"it has\") before \"been\".",
    },
    ContextualPattern { needle: "its a", target_sub: "its", replacement: "it's", message: "Use contraction \"it's\" (\"it is\") before \"a\"." },
    ContextualPattern { needle: "its an", target_sub: "its", replacement: "it's", message: "Use contraction \"it's\" (\"it is\") before \"an\"." },
    ContextualPattern { needle: "better then", target_sub: "then", replacement: "than", message: "Use \"than\" for comparisons after \"better\"." },
    ContextualPattern { needle: "more then", target_sub: "then", replacement: "than", message: "Use \"than\" for comparisons after \"more\"." },
    ContextualPattern { needle: "less then", target_sub: "then", replacement: "than", message: "Use \"than\" for comparisons after \"less\"." },
    ContextualPattern { needle: "rather then", target_sub: "then", replacement: "than", message: "Use \"than\" after \"rather\"." },
    ContextualPattern { needle: "other then", target_sub: "then", replacement: "than", message: "Use \"than\" after \"other\"." },
    ContextualPattern { needle: "greater then", target_sub: "then", replacement: "than", message: "Use \"than\" for comparisons after \"greater\"." },
    ContextualPattern { needle: "the affect", target_sub: "affect", replacement: "effect", message: "Use noun \"effect\" after \"the\"." },
    ContextualPattern { needle: "an affect", target_sub: "affect", replacement: "effect", message: "Use noun \"effect\" after \"an\"." },
    ContextualPattern { needle: "side affect", target_sub: "affect", replacement: "effect", message: "Use noun \"effect\" in \"side effect\"." },
    ContextualPattern {
        needle: "cause and affect",
        target_sub: "affect",
        replacement: "effect",
        message: "Use noun \"effect\" in \"cause and effect\".",
    },
];

const PT_PATTERNS: &[ContextualPattern] = &[
    ContextualPattern {
        needle: "cada vez mas",
        target_sub: "mas",
        replacement: "mais",
        message: "Use o advérbio de intensidade \"mais\" em \"cada vez mais\".",
    },
    ContextualPattern {
        needle: "o mas importante",
        target_sub: "mas",
        replacement: "mais",
        message: "Use \"mais\" antes do adjetivo \"importante\".",
    },
    ContextualPattern {
        needle: "mas rápido",
        target_sub: "mas",
        replacement: "mais",
        message: "Use \"mais\" para comparação ou intensidade antes de \"rápido\".",
    },
    ContextualPattern {
        needle: "mas fácil",
        target_sub: "mas",
        replacement: "mais",
        message: "Use \"mais\" para comparação ou intensidade antes de \"fácil\".",
    },
    ContextualPattern {
        needle: "mal humor",
        target_sub: "mal",
        replacement: "mau",
        message: "Use o adjetivo \"mau\" (oposto de \"bom\") antes de \"humor\".",
    },
    ContextualPattern {
        needle: "mal caráter",
        target_sub: "mal",
        replacement: "mau",
        message: "Use o adjetivo \"mau\" (oposto de \"bom\") antes de \"caráter\".",
    },
    ContextualPattern {
        needle: "mau feito",
        target_sub: "mau",
        replacement: "mal",
        message: "Use o advérbio \"mal\" (oposto de \"bem\") antes do particípio \"feito\".",
    },
    ContextualPattern {
        needle: "passou mau",
        target_sub: "mau",
        replacement: "mal",
        message: "Use o advérbio \"mal\" (oposto de \"bem\") com o verbo \"passar\".",
    },
    ContextualPattern {
        needle: "a muito tempo",
        target_sub: "a",
        replacement: "há",
        message: "Use \"há\" para indicar tempo transcorrido (\"há muito tempo\").",
    },
    ContextualPattern {
        needle: "daqui há", target_sub: "há", replacement: "a", message: "Para tempo futuro (\"daqui a\"), use a preposição \"a\"."
    },
    ContextualPattern {
        needle: "há partir de",
        target_sub: "há",
        replacement: "a",
        message: "Na locução \"a partir de\", use a preposição \"a\" sem \"h\".",
    },
    ContextualPattern {
        needle: "aonde fica",
        target_sub: "aonde",
        replacement: "onde",
        message: "Use \"onde\" com verbos estáticos como \"ficar\".",
    },
    ContextualPattern {
        needle: "aonde está",
        target_sub: "aonde",
        replacement: "onde",
        message: "Use \"onde\" com verbos estáticos como \"estar\".",
    },
    ContextualPattern {
        needle: "seção de cinema",
        target_sub: "seção",
        replacement: "sessão",
        message: "Use \"sessão\" para evento ou período de exibição.",
    },
    ContextualPattern {
        needle: "seção plenária", target_sub: "seção", replacement: "sessão", message: "Use \"sessão\" para reunião ou encontro."
    },
    ContextualPattern {
        needle: "sessão de livros",
        target_sub: "sessão",
        replacement: "seção",
        message: "Use \"seção\" para divisão ou departamento.",
    },
    ContextualPattern {
        needle: "sessão do artigo",
        target_sub: "sessão",
        replacement: "seção",
        message: "Use \"seção\" para parte ou subdivisão de um texto.",
    },
    ContextualPattern {
        needle: "sessão de direitos",
        target_sub: "sessão",
        replacement: "cessão",
        message: "Use \"cessão\" no sentido de ceder ou transferir direitos.",
    },
    ContextualPattern {
        needle: "seção de direitos",
        target_sub: "seção",
        replacement: "cessão",
        message: "Use \"cessão\" no sentido de ceder ou transferir direitos.",
    },
    ContextualPattern {
        needle: "o porque",
        target_sub: "porque",
        replacement: "porquê",
        message: "Substantivado após artigo (\"o porquê\"), escreve-se junto e com acento.",
    },
    ContextualPattern {
        needle: "um porque",
        target_sub: "porque",
        replacement: "porquê",
        message: "Substantivado após artigo (\"um porquê\"), escreve-se junto e com acento.",
    },
];

const ES_PATTERNS: &[ContextualPattern] = &[
    ContextualPattern {
        needle: "haber si",
        target_sub: "haber",
        replacement: "a ver",
        message: "Use la locución \"a ver\" (mirar o comprobar) antes de \"si\".",
    },
    ContextualPattern {
        needle: "haber qué",
        target_sub: "haber",
        replacement: "a ver",
        message: "Use \"a ver qué\" para expresar expectativa o comprobación.",
    },
    ContextualPattern { needle: "debe a ver", target_sub: "a ver", replacement: "haber", message: "Use el verbo \"haber\" tras \"debe\"." },
    ContextualPattern { needle: "puede a ver", target_sub: "a ver", replacement: "haber", message: "Use el verbo \"haber\" tras \"puede\"." },
    ContextualPattern {
        needle: "por hay",
        target_sub: "hay",
        replacement: "ahí",
        message: "Use el adverbio de lugar \"ahí\" en la expresión \"por ahí\".",
    },
    ContextualPattern { needle: "de hay", target_sub: "hay", replacement: "ahí", message: "Use el adverbio \"ahí\" en \"de ahí\"." },
    ContextualPattern { needle: "ahí muchos", target_sub: "ahí", replacement: "hay", message: "Use el verbo \"hay\" (haber) antes de \"muchos\"." },
    ContextualPattern { needle: "ahí muchas", target_sub: "ahí", replacement: "hay", message: "Use el verbo \"hay\" (haber) antes de \"muchas\"." },
    ContextualPattern {
        needle: "¡hay!",
        target_sub: "hay",
        replacement: "ay",
        message: "Use la interjección \"ay\" para expresar sorpresa o dolor.",
    },
    ContextualPattern {
        needle: "ha echo",
        target_sub: "echo",
        replacement: "hecho",
        message: "Use el participio \"hecho\" (del verbo \"hacer\") con el auxiliar \"ha\".",
    },
    ContextualPattern {
        needle: "he echo",
        target_sub: "echo",
        replacement: "hecho",
        message: "Use el participio \"hecho\" (del verbo \"hacer\") con el auxiliar \"he\".",
    },
    ContextualPattern {
        needle: "han echo",
        target_sub: "echo",
        replacement: "hecho",
        message: "Use el participio \"hecho\" (del verbo \"hacer\") con el auxiliar \"han\".",
    },
    ContextualPattern {
        needle: "hemos echo",
        target_sub: "echo",
        replacement: "hecho",
        message: "Use el participio \"hecho\" (del verbo \"hacer\") con \"hemos\".",
    },
    ContextualPattern { needle: "fue echo", target_sub: "echo", replacement: "hecho", message: "Use el participio \"hecho\" tras \"fue\"." },
    ContextualPattern { needle: "está echo", target_sub: "echo", replacement: "hecho", message: "Use el participio \"hecho\" tras \"está\"." },
    ContextualPattern {
        needle: "hecho de menos",
        target_sub: "hecho",
        replacement: "echo",
        message: "La expresión \"echar de menos\" usa \"echo\" (sin \"h\").",
    },
    ContextualPattern { needle: "una ves", target_sub: "ves", replacement: "vez", message: "Use el sustantivo \"vez\" en \"una vez\"." },
    ContextualPattern { needle: "otra ves", target_sub: "ves", replacement: "vez", message: "Use el sustantivo \"vez\" en \"otra vez\"." },
    ContextualPattern { needle: "cada ves", target_sub: "ves", replacement: "vez", message: "Use el sustantivo \"vez\" en \"cada vez\"." },
    ContextualPattern { needle: "tal ves", target_sub: "ves", replacement: "vez", message: "Use el sustantivo \"vez\" en \"tal vez\"." },
    ContextualPattern { needle: "en ves de", target_sub: "ves", replacement: "vez", message: "Use el sustantivo \"vez\" en \"en vez de\"." },
    ContextualPattern { needle: "si lo vez", target_sub: "vez", replacement: "ves", message: "Use el verbo \"ves\" (de \"ver\") tras \"si lo\"." },
    ContextualPattern { needle: "como vez", target_sub: "vez", replacement: "ves", message: "Use el verbo \"ves\" (de \"ver\") en \"como ves\"." },
    ContextualPattern {
        needle: "ojalá halla",
        target_sub: "halla",
        replacement: "haya",
        message: "Use \"haya\" (subjuntivo de \"haber\") después de \"ojalá\".",
    },
    ContextualPattern {
        needle: "espero que halla",
        target_sub: "halla",
        replacement: "haya",
        message: "Use \"haya\" (de \"haber\") en \"espero que haya\".",
    },
    ContextualPattern {
        needle: "aunque halla",
        target_sub: "halla",
        replacement: "haya",
        message: "Use \"haya\" (de \"haber\") después de \"aunque\".",
    },
    ContextualPattern {
        needle: "se haya en",
        target_sub: "haya",
        replacement: "halla",
        message: "Use \"halla\" (del verbo \"hallar\", encontrarse) en \"se halla en\".",
    },
    ContextualPattern {
        needle: "si no que",
        target_sub: "si no",
        replacement: "sino",
        message: "Use la conjunción adversativa \"sino\" en \"sino que\".",
    },
    ContextualPattern {
        needle: "sino vienes",
        target_sub: "sino",
        replacement: "si no",
        message: "Use \"si no\" (condicional + negación) antes de \"vienes\".",
    },
    ContextualPattern {
        needle: "sino llueve",
        target_sub: "sino",
        replacement: "si no",
        message: "Use \"si no\" (condicional + negación) antes de \"llueve\".",
    },
    ContextualPattern {
        needle: "sino puedes",
        target_sub: "sino",
        replacement: "si no",
        message: "Use \"si no\" (condicional + negación) antes de \"puedes\".",
    },
    ContextualPattern {
        needle: "¿porque",
        target_sub: "porque",
        replacement: "por qué",
        message: "En preguntas directas, use \"por qué\" separado y con tilde.",
    },
    ContextualPattern {
        needle: "no sé porque",
        target_sub: "porque",
        replacement: "por qué",
        message: "En interrogativas indirectas (\"no sé por qué\"), use \"por qué\".",
    },
    ContextualPattern {
        needle: "dime porque",
        target_sub: "porque",
        replacement: "por qué",
        message: "En interrogativas indirectas (\"dime por qué\"), use \"por qué\".",
    },
];

const EN_REDUNDANCIES: &[(&str, &str)] = &[
    ("due to the fact that", "because"),
    ("at this point in time", "now"),
    ("for the purpose of", "for"),
    ("each and every", "each"),
    ("in order to", "to"),
    ("very unique", "unique"),
];

const PT_REDUNDANCIES: &[(&str, &str)] = &[
    ("devido ao fato de que", "porque"),
    ("com o intuito de", "para"),
    ("entrar para dentro", "entrar"),
    ("sair para fora", "sair"),
    ("elo de ligação", "elo"),
    ("há anos atrás", "há anos"),
    ("subir para cima", "subir"),
    ("descer para baixo", "descer"),
];

const ES_REDUNDANCIES: &[(&str, &str)] =
    &[("subir para arriba", "subir"), ("bajar para abajo", "bajar"), ("entrar para adentro", "entrar"), ("salir para afuera", "salir")];

/// Runs conservative delimiter/quote, spacing, contextual paronym, and
/// redundancy checks for English, Portuguese, and Spanish text.
pub(crate) fn check(text: &str, lang: ProofLang) -> Vec<Issue> {
    let Some(group) = lang_group(lang) else {
        return Vec::new();
    };
    if text.is_empty() {
        return Vec::new();
    }
    let url_spans = collect_url_spans(text);
    let code_spans = collect_code_spans(text);
    let mut out = Vec::new();
    check_balanced_delimiters(text, &url_spans, group, lang, &mut out);
    check_balanced_straight_double_quotes(text, &url_spans, group, lang, &mut out);
    check_bracket_spacing(text, &url_spans, group, lang, &mut out);
    check_missing_space_after_comma_semicolon(text, &url_spans, group, lang, &mut out);

    let folded = FoldedText::new(text);
    check_contextual(text, &folded, &code_spans, &url_spans, group, lang, &mut out);
    check_redundancies(text, &folded, &code_spans, group, lang, &mut out);

    out.sort_by_key(|i| (i.start, i.end));
    out
}

/// Lowercased text paired with a map back to valid UTF-8 byte boundaries in the
/// original string so arbitrary Unicode input never breaks byte slicing.
struct FoldedText {
    lower: String,
    orig_bounds: Vec<usize>,
}

impl FoldedText {
    fn new(text: &str) -> Self {
        let mut lower = String::with_capacity(text.len());
        let mut orig_bounds = Vec::with_capacity(text.len() + 1);
        for (orig_start, ch) in text.char_indices() {
            let mut first = true;
            for lc in ch.to_lowercase() {
                let mut buf = [0u8; 4];
                let s = lc.encode_utf8(&mut buf);
                lower.push_str(s);
                for _ in 0..s.len() {
                    if first {
                        orig_bounds.push(orig_start);
                        first = false;
                    } else {
                        orig_bounds.push(usize::MAX);
                    }
                }
            }
        }
        orig_bounds.push(text.len());
        Self { lower, orig_bounds }
    }

    fn map_range(&self, lower_start: usize, lower_end: usize) -> Option<(usize, usize)> {
        let orig_start = *self.orig_bounds.get(lower_start)?;
        let orig_end = *self.orig_bounds.get(lower_end)?;
        (orig_start != usize::MAX && orig_end != usize::MAX && orig_start <= orig_end).then_some((orig_start, orig_end))
    }
}

fn delim_slot(ch: char) -> Option<usize> {
    match ch {
        '(' => Some(0),
        '[' => Some(1),
        '“' => Some(2),
        '«' => Some(3),
        _ => None,
    }
}

fn check_balanced_delimiters(text: &str, url_spans: &[Range<usize>], group: LangGroup, lang: ProofLang, out: &mut Vec<Issue>) {
    let mut stack: Vec<(char, usize)> = Vec::new();
    let mut open_counts = [0usize; 4];
    let mut in_backticks = false;
    let mut line_start = 0usize;

    for (idx, ch) in text.char_indices() {
        if ch == '\n' {
            line_start = idx + 1;
            continue;
        }
        if ch == '`' {
            in_backticks = !in_backticks;
            continue;
        }
        if in_backticks || index_in_spans(url_spans, idx) {
            continue;
        }
        if matches!(ch, '(' | ')') && is_emoticon_paren(text, idx) {
            continue;
        }
        if let Some(slot) = delim_slot(ch) {
            open_counts[slot] += 1;
            stack.push((ch, idx));
            continue;
        }
        let expected_open = match ch {
            ')' => Some(('(', 0)),
            ']' => Some(('[', 1)),
            '”' => Some(('“', 2)),
            '»' => Some(('«', 3)),
            _ => None,
        };
        let Some((open, open_slot)) = expected_open else {
            continue;
        };
        if ch == ')' && is_list_marker_close(text, line_start, idx) {
            continue;
        }
        if open_counts[open_slot] == 0 {
            out.push(unmatched_close_issue(ch, idx, group, lang));
            continue;
        }
        if let Some(pos) = stack.iter().rposition(|(c, _)| *c == open) {
            for (unclosed, u_idx) in stack.drain((pos + 1)..) {
                if let Some(slot) = delim_slot(unclosed) {
                    open_counts[slot] -= 1;
                }
                out.push(unclosed_issue(unclosed, u_idx, group, lang));
            }
            if let Some((closed, _)) = stack.pop()
                && let Some(slot) = delim_slot(closed)
            {
                open_counts[slot] -= 1;
            }
        }
    }

    for (unclosed, idx) in stack {
        // Multi-paragraph quotations open each paragraph with a quote mark and close only on the final paragraph.
        if matches!(unclosed, '“' | '«') && text.get(..idx).is_some_and(|before| before.trim().is_empty()) {
            continue;
        }
        out.push(unclosed_issue(unclosed, idx, group, lang));
    }
}

fn is_emoticon_paren(text: &str, idx: usize) -> bool {
    let Some(before) = text.get(..idx) else {
        return false;
    };
    for prefix in [":-", ";-", ":", ";", "="] {
        if let Some(rest) = before.strip_suffix(prefix) {
            return rest.chars().next_back().is_none_or(|c| c.is_whitespace() || matches!(c, '(' | '['));
        }
    }
    false
}

fn is_list_marker_close(text: &str, line_start: usize, close_idx: usize) -> bool {
    let Some(prefix) = text.get(line_start..close_idx) else {
        return false;
    };
    let prefix = prefix.trim_start();
    let len = prefix.len();
    (1..=3).contains(&len) && (prefix.chars().all(|c| c.is_ascii_digit()) || len == 1 && prefix.chars().all(|c| c.is_ascii_alphabetic()))
}

fn unclosed_issue(ch: char, idx: usize, group: LangGroup, lang: ProofLang) -> Issue {
    let message = match group {
        LangGroup::Pt => format!("Delimitador \"{ch}\" aberto sem fechamento correspondente."),
        LangGroup::Es => format!("Se abrió \"{ch}\" sin un delimitador de cierre correspondiente."),
        LangGroup::En => format!("Opening \"{ch}\" does not have a matching closing delimiter."),
    };
    Issue { start: idx, end: idx.saturating_add(ch.len_utf8()), kind: IssueKind::Grammar, message, suggestions: Vec::new(), lang }
}

fn unmatched_close_issue(ch: char, idx: usize, group: LangGroup, lang: ProofLang) -> Issue {
    let message = match group {
        LangGroup::Pt => format!("Delimitador \"{ch}\" sem abertura correspondente."),
        LangGroup::Es => format!("El delimitador \"{ch}\" aparece sin apertura correspondiente."),
        LangGroup::En => format!("Closing \"{ch}\" does not have a matching opening delimiter."),
    };
    Issue { start: idx, end: idx.saturating_add(ch.len_utf8()), kind: IssueKind::Grammar, message, suggestions: Vec::new(), lang }
}

fn check_balanced_straight_double_quotes(text: &str, url_spans: &[Range<usize>], group: LangGroup, lang: ProofLang, out: &mut Vec<Issue>) {
    let mut in_backticks = false;
    let mut raw_quotes = Vec::new();
    for (idx, ch) in text.char_indices() {
        if ch == '`' {
            in_backticks = !in_backticks;
            continue;
        }
        if in_backticks || ch != '"' || index_in_spans(url_spans, idx) {
            continue;
        }
        let prev = text.get(..idx).and_then(|s| s.chars().next_back());
        let next = text.get(idx + 1..).and_then(|s| s.chars().next());
        let is_inch_candidate = prev.is_some_and(|c| c.is_ascii_digit()) && !next.is_some_and(char::is_alphabetic);
        let is_closing_style = prev.is_some_and(|c| !c.is_whitespace())
            && next.is_none_or(|c| c.is_whitespace() || matches!(c, '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '—' | '-'));
        let opens_immediately_before_number =
            text.get(..idx).is_some_and(|before| before.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.' || c == ',').ends_with('"'));
        let followed_by_space = next.is_some_and(char::is_whitespace);
        raw_quotes.push((idx, is_inch_candidate, is_closing_style, opens_immediately_before_number, followed_by_space));
    }

    let mut suffix_closes = vec![false; raw_quotes.len()];
    let mut next_non_inch_closes = false;
    for i in (0..raw_quotes.len()).rev() {
        suffix_closes[i] = next_non_inch_closes;
        if !raw_quotes[i].1 {
            next_non_inch_closes = raw_quotes[i].2;
        }
    }

    let mut positions = Vec::with_capacity(raw_quotes.len());
    for (i, &(idx, is_inch_candidate, _, opens_immediately_before_number, followed_by_space)) in raw_quotes.iter().enumerate() {
        if !is_inch_candidate {
            positions.push(idx);
            continue;
        }
        let in_open_quote = !positions.len().is_multiple_of(2);
        if !in_open_quote {
            continue;
        }
        let is_nested_inch_mark = followed_by_space && !opens_immediately_before_number && suffix_closes[i];
        if !is_nested_inch_mark {
            positions.push(idx);
        }
    }

    if positions.len() % 2 == 1
        && let Some(&last_idx) = positions.last()
    {
        let is_paragraph_start_quote = positions.len() == 1 && text.get(..last_idx).is_some_and(|before| before.trim().is_empty());
        if !is_paragraph_start_quote {
            let message = match group {
                LangGroup::Pt => "Há uma aspa dupla sem par correspondente neste parágrafo.".to_owned(),
                LangGroup::Es => "Falta una comilla doble de cierre o apertura en este párrafo.".to_owned(),
                LangGroup::En => "Unmatched straight double quotation mark in this paragraph.".to_owned(),
            };
            out.push(Issue { start: last_idx, end: last_idx.saturating_add(1), kind: IssueKind::Grammar, message, suggestions: Vec::new(), lang });
        }
    }
}

fn check_bracket_spacing(text: &str, url_spans: &[Range<usize>], group: LangGroup, lang: ProofLang, out: &mut Vec<Issue>) {
    let mut in_backticks = false;
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    for i in 0..chars.len() {
        let (idx, ch) = chars[i];
        if ch == '`' {
            in_backticks = !in_backticks;
            continue;
        }
        if in_backticks || index_in_spans(url_spans, idx) {
            continue;
        }
        if matches!(ch, '(' | '[')
            && let Some(&(sp_idx, ' ')) = chars.get(i + 1)
            && let Some(&(_, after_sp)) = chars.get(i + 2)
            && !after_sp.is_whitespace()
        {
            let message = match group {
                LangGroup::Pt => format!("Remova o espaço extra logo após \"{ch}\"."),
                LangGroup::Es => format!("Elimine el espacio extra después de \"{ch}\"."),
                LangGroup::En => format!("Remove the extra space immediately after \"{ch}\"."),
            };
            out.push(Issue { start: idx, end: sp_idx.saturating_add(1), kind: IssueKind::Grammar, message, suggestions: vec![ch.to_string()], lang });
        }

        if matches!(ch, ')' | ']')
            && i >= 2
            && let (Some(&(sp_idx, ' ')), Some(&(_, before_sp))) = (chars.get(i - 1), chars.get(i - 2))
            && !before_sp.is_whitespace()
            && !matches!(before_sp, '(' | '[')
        {
            let message = match group {
                LangGroup::Pt => format!("Remova o espaço extra antes de \"{ch}\"."),
                LangGroup::Es => format!("Elimine el espacio extra antes de \"{ch}\"."),
                LangGroup::En => format!("Remove the extra space immediately before \"{ch}\"."),
            };
            out.push(Issue { start: sp_idx, end: idx.saturating_add(1), kind: IssueKind::Grammar, message, suggestions: vec![ch.to_string()], lang });
        }
    }
}

fn check_missing_space_after_comma_semicolon(text: &str, url_spans: &[Range<usize>], group: LangGroup, lang: ProofLang, out: &mut Vec<Issue>) {
    let mut in_backticks = false;
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    for i in 0..chars.len() {
        let (idx, ch) = chars[i];
        if ch == '`' {
            in_backticks = !in_backticks;
            continue;
        }
        if in_backticks || !matches!(ch, ',' | ';') || i == 0 || i + 1 >= chars.len() {
            continue;
        }
        let prev = chars[i - 1].1;
        let next = chars[i + 1].1;
        if (prev.is_alphabetic() || matches!(prev, ')' | ']' | '”' | '»')) && next.is_alphabetic() && !index_in_spans(url_spans, idx) {
            let message = match group {
                LangGroup::Pt => format!("Insira um espaço após \"{ch}\"."),
                LangGroup::Es => format!("Agregue un espacio después de \"{ch}\"."),
                LangGroup::En => format!("Add a space after \"{ch}\"."),
            };
            out.push(Issue { start: idx, end: idx.saturating_add(1), kind: IssueKind::Grammar, message, suggestions: vec![format!("{ch} ")], lang });
        }
    }
}

fn push_url_span(text: &str, start: usize, mut end: usize, spans: &mut Vec<Range<usize>>) {
    let Some(mut token) = text.get(start..end) else {
        return;
    };
    if !(token.contains("://") || token.starts_with("www.")) {
        return;
    }
    let mut open_parens = 0usize;
    let mut close_parens = 0usize;
    let mut open_brackets = 0usize;
    let mut close_brackets = 0usize;
    for ch in token.chars() {
        match ch {
            '(' => open_parens += 1,
            ')' => close_parens += 1,
            '[' => open_brackets += 1,
            ']' => close_brackets += 1,
            _ => {}
        }
    }
    while let Some(last) = token.chars().next_back() {
        let trim = match last {
            '.' | ',' | ';' | ':' | '!' | '?' | '"' | '\'' | '”' | '’' | '»' => true,
            ')' if close_parens > open_parens => {
                close_parens -= 1;
                true
            }
            ']' if close_brackets > open_brackets => {
                close_brackets -= 1;
                true
            }
            _ => false,
        };
        if !trim {
            break;
        }
        end -= last.len_utf8();
        token = &text[start..end];
    }
    if start < end {
        spans.push(start..end);
    }
}

fn collect_url_spans(text: &str) -> Vec<Range<usize>> {
    let mut spans = Vec::new();
    let mut token_start = None;
    for (idx, ch) in text.char_indices() {
        if ch.is_whitespace() {
            if let Some(start) = token_start.take() {
                push_url_span(text, start, idx, &mut spans);
            }
        } else if token_start.is_none() {
            token_start = Some(idx);
        }
    }
    if let Some(start) = token_start {
        push_url_span(text, start, text.len(), &mut spans);
    }
    spans
}

fn collect_code_spans(text: &str) -> Vec<Range<usize>> {
    let mut spans = Vec::new();
    let mut open = None;
    for (idx, ch) in text.char_indices() {
        if ch == '`' {
            match open.take() {
                Some(start) => spans.push(start..idx + 1),
                None => open = Some(idx),
            }
        }
    }
    spans
}

fn index_in_spans(spans: &[Range<usize>], idx: usize) -> bool {
    if spans.is_empty() {
        return false;
    }
    let pos = spans.partition_point(|r| r.end <= idx);
    spans.get(pos).is_some_and(|r| r.start <= idx && idx < r.end)
}

fn range_overlaps_spans(spans: &[Range<usize>], start: usize, end: usize) -> bool {
    if spans.is_empty() {
        return false;
    }
    let pos = spans.partition_point(|r| r.end <= start);
    spans.get(pos).is_some_and(|r| r.start < end && start < r.end)
}

fn preceded_by_word(text: &str, start: usize, word: &str) -> bool {
    let before = text.get(..start).unwrap_or("").trim_end();
    if let Some(prefix_end) = before.len().checked_sub(word.len())
        && before.is_char_boundary(prefix_end)
        && before.get(prefix_end..) == Some(word)
    {
        return left_boundary(before, prefix_end);
    }
    false
}

fn followed_by_comparison_target(text: &str, end: usize) -> bool {
    let after = text.get(end..).unwrap_or("").trim_start();
    let Some(first) = after.chars().next() else {
        return false;
    };
    if !first.is_alphanumeric() {
        return false;
    }
    let word_end = after.find(|c: char| !c.is_alphanumeric()).unwrap_or(after.len());
    !matches!(&after[..word_end], "and" | "or" | "but" | "so" | "yet" | "when" | "while" | "until")
}

fn check_contextual(
    text: &str,
    folded: &FoldedText,
    code_spans: &[Range<usize>],
    url_spans: &[Range<usize>],
    group: LangGroup,
    lang: ProofLang,
    out: &mut Vec<Issue>,
) {
    let patterns = match group {
        LangGroup::En => EN_PATTERNS,
        LangGroup::Pt => PT_PATTERNS,
        LangGroup::Es => ES_PATTERNS,
    };
    for pattern in patterns {
        let mut cursor = 0usize;
        while let Some(rel) = folded.lower.get(cursor..).and_then(|s| s.find(pattern.needle)) {
            let start = cursor + rel;
            let end = start + pattern.needle.len();
            let skip_pt_future =
                group == LangGroup::Pt && pattern.target_sub == "a" && pattern.replacement == "há" && preceded_by_word(&folded.lower, start, "daqui");
            let skip_temporal_then = group == LangGroup::En
                && matches!(pattern.needle, "better then" | "more then" | "other then")
                && !followed_by_comparison_target(&folded.lower, end);
            let skip_hyphenated_a = group == LangGroup::En
                && pattern.needle == "its a"
                && folded.lower.get(end..).is_some_and(|rest| rest.starts_with('-'));
            if !skip_pt_future
                && !skip_temporal_then
                && !skip_hyphenated_a
                && has_word_boundaries(&folded.lower, start, end)
                && let Some(sub_rel) = pattern.needle.find(pattern.target_sub)
            {
                let sub_start = start + sub_rel;
                let sub_end = sub_start + pattern.target_sub.len();
                if let Some((orig_start, orig_end)) = folded.map_range(sub_start, sub_end)
                    && !range_overlaps_spans(code_spans, orig_start, orig_end)
                    && !range_overlaps_spans(url_spans, orig_start, orig_end)
                    && let Some(orig) = text.get(orig_start..orig_end)
                {
                    let suggestion = match_case(orig, pattern.replacement);
                    out.push(Issue {
                        start: orig_start,
                        end: orig_end,
                        kind: IssueKind::Grammar,
                        message: pattern.message.to_owned(),
                        suggestions: vec![suggestion],
                        lang,
                    });
                }
            }
            cursor = end;
        }
    }
    if group == LangGroup::Pt {
        check_pt_end_of_question(text, folded, code_spans, url_spans, lang, out);
    }
}

fn check_pt_end_of_question(
    text: &str,
    folded: &FoldedText,
    code_spans: &[Range<usize>],
    url_spans: &[Range<usize>],
    lang: ProofLang,
    out: &mut Vec<Issue>,
) {
    for (needle, target_sub) in [("porque?", "porque"), ("por que?", "por que")] {
        let mut cursor = 0usize;
        while let Some(rel) = folded.lower.get(cursor..).and_then(|s| s.find(needle)) {
            let start = cursor + rel;
            let target_end = start + target_sub.len();
            let is_noun = ["o", "os", "um", "uns"].iter().any(|det| preceded_by_word(&folded.lower, start, det));
            if !is_noun
                && left_boundary(&folded.lower, start)
                && let Some((orig_start, orig_end)) = folded.map_range(start, target_end)
                && !range_overlaps_spans(code_spans, orig_start, orig_end)
                && !range_overlaps_spans(url_spans, orig_start, orig_end)
                && let Some(orig) = text.get(orig_start..orig_end)
            {
                let suggestion = match_case(orig, "por quê");
                out.push(Issue {
                    start: orig_start,
                    end: orig_end,
                    kind: IssueKind::Grammar,
                    message: "Em fim de frase antes de ponto de interrogação, use \"por quê\".".to_owned(),
                    suggestions: vec![suggestion],
                    lang,
                });
            }
            cursor = start + needle.len();
        }
    }
}

fn check_redundancies(text: &str, folded: &FoldedText, code_spans: &[Range<usize>], group: LangGroup, lang: ProofLang, out: &mut Vec<Issue>) {
    let table = match group {
        LangGroup::En => EN_REDUNDANCIES,
        LangGroup::Pt => PT_REDUNDANCIES,
        LangGroup::Es => ES_REDUNDANCIES,
    };
    for &(phrase, replacement) in table {
        let mut cursor = 0usize;
        while let Some(rel) = folded.lower.get(cursor..).and_then(|s| s.find(phrase)) {
            let start = cursor + rel;
            let end = start + phrase.len();
            if has_word_boundaries(&folded.lower, start, end)
                && let Some((orig_start, orig_end)) = folded.map_range(start, end)
                && !range_overlaps_spans(code_spans, orig_start, orig_end)
                && let Some(orig) = text.get(orig_start..orig_end)
            {
                let suggestion = match_case(orig, replacement);
                let message = match group {
                    LangGroup::Pt => format!("Expressão redundante; prefira \"{suggestion}\"."),
                    LangGroup::Es => format!("Expresión redundante; prefiera \"{suggestion}\"."),
                    LangGroup::En => format!("Wordy phrasing; consider \"{suggestion}\"."),
                };
                out.push(Issue { start: orig_start, end: orig_end, kind: IssueKind::Grammar, message, suggestions: vec![suggestion], lang });
            }
            cursor = end;
        }
    }
}

fn left_boundary(text: &str, start: usize) -> bool {
    text.get(..start).and_then(|s| s.chars().next_back()).is_none_or(|c| !c.is_alphanumeric())
}

fn has_word_boundaries(text: &str, start: usize, end: usize) -> bool {
    let left_ok = left_boundary(text, start);
    let right_ok = text.get(end..).and_then(|s| s.chars().next()).is_none_or(|c| !c.is_alphanumeric());
    left_ok && right_ok
}

fn match_case(original: &str, replacement: &str) -> String {
    if original.chars().next().is_some_and(char::is_uppercase) {
        let mut chars = replacement.chars();
        match chars.next() {
            Some(first) => first.to_uppercase().chain(chars).collect(),
            None => String::new(),
        }
    } else {
        replacement.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Issue, check_grammar_in, check_text};

    fn spans<'a>(text: &'a str, issues: &[Issue]) -> Vec<(&'a str, Vec<String>)> {
        issues.iter().map(|i| (&text[i.start..i.end], i.suggestions.clone())).collect()
    }

    #[test]
    fn delimiter_quote_and_spacing_checks_across_en_pt_es() {
        let en = check_grammar_in("Review the (unfinished note.", ProofLang::En);
        assert!(en.iter().any(|i| i.kind == IssueKind::Grammar && i.message.contains("matching closing")), "{en:?}");

        let pt = check_grammar_in("Ele disse “olá sem fechar.", ProofLang::Pt);
        assert!(pt.iter().any(|i| i.message.contains("fechamento")), "{pt:?}");

        let es = check_grammar_in("Cita «incompleta en español.", ProofLang::Es);
        assert!(es.iter().any(|i| i.message.contains("cierre")), "{es:?}");

        let q = check_grammar_in(r#"She wrote "open quote only."#, ProofLang::En);
        assert!(q.iter().any(|i| i.message.contains("quotation mark")), "{q:?}");

        let spaced = check_grammar_in("Check ( this item ).", ProofLang::En);
        assert_eq!(spans("Check ( this item ).", &spaced), [("( ", vec!["(".into()]), (" )", vec![")".into()])]);

        let comma = check_grammar_in("Olá,mundo;teste.", ProofLang::Pt);
        assert_eq!(spans("Olá,mundo;teste.", &comma), [(",", vec![", ".into()]), (";", vec!["; ".into()])]);
    }

    #[test]
    fn suppresses_false_positives_on_inches_emoticons_urls_numbers_lists_and_code() {
        for (sample, lang) in [
            ("Don't forget O'Brien's 27\" monitor (verified [ok]) :).", ProofLang::En),
            ("1) First item\na) Second item\nThe number is 1,000 and 3.14.", ProofLang::En),
            ("See https://example.com/a,b?x=(1 and `(unclosed` inline code.", ProofLang::En),
            ("Números como 10,5 ou 2,340 estão corretos «com aspas» ;).", ProofLang::Pt),
            ("El valor 1,500 cumple «con estilo» (sin errores) :-).", ProofLang::Es),
        ] {
            let found = check(sample, lang);
            assert!(found.is_empty(), "expected no false positives for {sample:?}, got {found:?}");
        }
    }

    #[test]
    fn contextual_paronyms_across_en_pt_es() {
        let en_text = "Their is a better then average team on it's own.";
        let en = check_grammar_in(en_text, ProofLang::En);
        assert_eq!(spans(en_text, &en), [("Their", vec!["There".into()]), ("then", vec!["than".into()]), ("it's", vec!["its".into()])]);

        let pt_text = "Ficou cada vez mas claro a muito tempo onde estava, mas não sei o porque. Ele foi porque?";
        let pt = check_grammar_in(pt_text, ProofLang::Pt);
        assert_eq!(
            spans(pt_text, &pt),
            [("mas", vec!["mais".into()]), ("a", vec!["há".into()]), ("porque", vec!["porquê".into()]), ("porque", vec!["por quê".into()]),]
        );

        let es_text = "Haber si ha echo otra ves lo que dijo, sino puedes esperar y dime porque.";
        let es = check_grammar_in(es_text, ProofLang::Es);
        assert_eq!(
            spans(es_text, &es),
            [
                ("Haber", vec!["A ver".into()]),
                ("echo", vec!["hecho".into()]),
                ("ves", vec!["vez".into()]),
                ("sino", vec!["si no".into()]),
                ("porque", vec!["por qué".into()]),
            ]
        );
    }

    #[test]
    fn redundancies_en_and_pt() {
        let en_text = "In order to finish due to the fact that we need it.";
        let en = check_grammar_in(en_text, ProofLang::En);
        assert_eq!(spans(en_text, &en), [("In order to", vec!["To".into()]), ("due to the fact that", vec!["because".into()])]);

        let pt_text = "Vamos subir para cima para fortalecer o elo de ligação.";
        let pt = check_grammar_in(pt_text, ProofLang::Pt);
        assert_eq!(spans(pt_text, &pt), [("subir para cima", vec!["subir".into()]), ("elo de ligação", vec!["elo".into()])]);
    }

    #[test]
    fn preserves_dialect_and_avoids_overlap_with_builtin_rules() {
        let gb = check_text("Their is colour.", &[(0..16, ProofLang::EnGb)]);
        assert!(
            gb.iter().any(|i| i.kind == IssueKind::Grammar && i.lang == ProofLang::EnGb && &gb_slice("Their is colour.", i) == "Their"),
            "{gb:?}"
        );

        // Built-in space-before-punctuation (" ,") overlaps with ",b", so only one mark is emitted on that span.
        let pt = check_grammar_in("Olá ,mundo.", ProofLang::Pt);
        let comma_marks: Vec<_> = pt.iter().filter(|i| i.start <= 5 && i.end >= 4).collect();
        assert_eq!(comma_marks.len(), 1, "{pt:?}");
    }

    fn gb_slice(s: &str, i: &Issue) -> String {
        s[i.start..i.end].to_string()
    }

    #[test]
    fn false_positive_and_edge_cases_from_review() {
        assert!(check("A roof over their heads.", ProofLang::En).is_empty());
        assert!(check("Thank you for your welcome message.", ProofLang::En).is_empty());
        assert!(check("Daqui a dias teremos uma resposta.", ProofLang::Pt).is_empty());
        assert!(check("Espero que se haya ubicado bien.", ProofLang::Es).is_empty());
        assert!(check("Use `their is` or `in order to` in code.", ProofLang::En).is_empty());
        assert!(check("She wrote \"2\".", ProofLang::En).is_empty());
        assert!(check("\u{00a0}https://example.com/(draft", ProofLang::En).is_empty());
        assert!(check("Is there going to be a meeting?", ProofLang::En).is_empty());
        assert!(check("(see https://example.com/a_(b))", ProofLang::En).is_empty());
        assert!(check("https://example.com/porque?", ProofLang::Pt).is_empty());

        let noun_q = "Você sabe o porque?";
        assert_eq!(spans(noun_q, &check(noun_q, ProofLang::Pt)), [("porque", vec!["porquê".into()])]);

        let verb_q = "Ele foi porque?";
        assert_eq!(spans(verb_q, &check(verb_q, ProofLang::Pt)), [("porque", vec!["por quê".into()])]);

        let code_then_prose = "`a,b` then c,d";
        let got = check(code_then_prose, ProofLang::En);
        assert_eq!(spans(code_then_prose, &got), [(",", vec![", ".into()])]);
        assert_eq!(got[0].start, 12);

        // Measurement inside a balanced quotation must not be mistaken for the closing quote,
        // and a valid closing quote after a digit must still be retained even if another quote opens later.
        assert!(check(r#"She said "The screen is 27" wide.""#, ProofLang::En).is_empty());
        assert!(check(r#"She said "The screen is 27" wide and 32" tall.""#, ProofLang::En).is_empty());
        let trailing_unclosed = check(r#"She wrote "2". Then she said "hello."#, ProofLang::En);
        assert_eq!(trailing_unclosed.len(), 1, "{trailing_unclosed:?}");
        assert_eq!(trailing_unclosed[0].start, 29);

        // IPv6 URL closing bracket stays in the URL span; outer prose bracket is still checked.
        assert!(check("https://[::1]", ProofLang::En).is_empty());
        assert!(check("[see https://[::1]]", ProofLang::En).is_empty());
        let unmatched_ipv6 = check("https://[::1]]", ProofLang::En);
        assert_eq!(unmatched_ipv6.len(), 1, "{unmatched_ipv6:?}");
        assert_eq!(unmatched_ipv6[0].start, 13);

        // Overlapping writing issues (unclosed `(` at 0..1 and spacing `( ` at 0..2) keep only the first.
        let overlap = check_grammar_in("( Word", ProofLang::En);
        assert_eq!(overlap.iter().filter(|i| i.start == 0).count(), 1, "{overlap:?}");
        assert_eq!(overlap[0].end, 1);
    }

    #[test]
    fn coderabbit_review_fixes_temporal_then_url_and_delimiters() {
        // Temporal "then" after "better" is preserved, while comparisons remain flagged.
        assert!(check("Life was better then.", ProofLang::En).is_empty());
        assert!(check("Life was better then, and simpler too.", ProofLang::En).is_empty());
        assert_eq!(spans("This is better then before.", &check("This is better then before.", ProofLang::En)), [("then", vec!["than".into()])]);

        // Contextual patterns must not fire inside URLs, while prose questions remain eligible.
        assert!(check("https://example.com/¿porque?", ProofLang::Es).is_empty());
        assert_eq!(spans("¿porque?", &check("¿porque?", ProofLang::Es)), [("porque", vec!["por qué".into()])]);

        // Unmatched closing delimiters with absent openers preserve crossing-delimiter diagnostics in linear time.
        let mismatched = format!("{}{}", "[".repeat(50), ")".repeat(50));
        let delim_issues = check(&mismatched, ProofLang::En);
        assert_eq!(delim_issues.len(), 100);
    }

    #[test]
    fn suppresses_p2_false_positives_and_multiparagraph_quotes() {
        for (sample, lang) in [
            ("Trabalhei muito mas não consegui.", ProofLang::Pt),
            ("Ele canta bem mas não dança.", ProofLang::Pt),
            ("Chegou, mas tarde demais.", ProofLang::Pt),
            ("Ele veio mas tarde.", ProofLang::Pt),
            ("Isso equivale a meses de trabalho.", ProofLang::Pt),
            ("Levou a anos de estudo.", ProofLang::Pt),
            ("Fue ahí que lo vi.", ProofLang::Es),
            ("“First paragraph of a long quoted speech.", ProofLang::En),
            ("\"First paragraph of a long quoted speech.", ProofLang::En),
            ("Its a-list cast.", ProofLang::En),
        ] {
            let found = check(sample, lang);
            assert!(found.is_empty(), "expected no false positives for {sample:?}, got {found:?}");
        }
    }
}
