use super::*;

/// An exception word of a pack keeps its breaks even with a letter the patterns never mention.
#[test]
fn pack_exception_words_need_no_pattern_letters() {
    let chars = |w: &str| w.chars().collect::<Vec<_>>();
    let p = Patterns::parse("1на 1ка ё-ка");
    let w = chars("ёка");
    assert!(pack_patterns_fit(ProofLang::Ru, &p, &w));
    assert_eq!(core_breaks_patterns(&p, &w), (vec![1], Source::Dictionary));
    assert!(!pack_patterns_fit(ProofLang::Ru, &p, &chars("ёна")));
}

/// CodeRabbit on craft-libs#484: a Turkish word with a suffix after an apostrophe is
/// hyphenated by the Turkish rules, part by part, never next to the apostrophe.
#[test]
fn turkish_apostrophe_suffixes_follow_turkish_rules() {
    let tr = |w: &str| hyphenate_word_in(w, &Limits::default(), ProofLang::Tr);
    assert_eq!(tr("Ankara'dan"), "An-ka-ra'dan");
    assert_eq!(tr("Türkiye'nin"), "Tür-ki-ye'nin");
    assert_eq!(tr("İstanbul'daki"), "İs-tan-bul'da-ki");
    assert_eq!(word_breaks_in("Ankara'dan", ProofLang::Tr).1, Source::Rules);
    assert_eq!(tr("Ankara"), "An-ka-ra", "no apostrophe: as before");
}

fn h(w: &str) -> String {
    hyphenate_word(w, &Limits::default())
}

#[cfg_attr(not(craft_proof_data), ignore = "needs the Language data (CRAFT_I18N_DIR)")]
#[test]
fn case_apostrophes_and_punctuation() {
    assert_eq!(h("Typography"), "Ty-pog-ra-phy");
    assert_eq!(h("TYPOGRAPHY"), "TYPOGRAPHY");
    assert_eq!(h("typography,"), "ty-pog-ra-phy,");
    assert_eq!(h("“typography”"), "“ty-pog-ra-phy”");
    assert_eq!(h("typography's"), "ty-pog-ra-phy's");
    assert_eq!(h("typography’s"), "ty-pog-ra-phy’s");
    assert_eq!(h("'typography'"), "'ty-pog-ra-phy'");
    // Compounds: each part separately, never next to the hyphen.
    assert_eq!(h("typography-composition"), "ty-pog-ra-phy-com-po-si-tion");
}

/// `hyphen_points`' limit checks as first written (a rescan of the letter run per point): the
/// reference for the linear version.
fn hyphen_points_ref(word: &str, lim: &Limits) -> Vec<usize> {
    let chars: Vec<char> = word.chars().collect();
    let (pts, _) = word_breaks(word);
    let min_before = lim.after_first.max(1);
    let min_after = lim.before_last.max(1);
    let run_of = |p: usize| {
        let mut a = p;
        while a > 0 && is_word_char(chars[a - 1]) {
            a -= 1;
        }
        let mut b = p;
        while b < chars.len() && is_word_char(chars[b]) {
            b += 1;
        }
        while a < b && is_apostrophe(chars[a]) {
            a += 1;
        }
        while b > a && is_apostrophe(chars[b - 1]) {
            b -= 1;
        }
        (a, b)
    };
    pts.into_iter()
        .filter(|&p| {
            let (a, b) = run_of(p);
            let run = &chars[a..b];
            let letters = run.iter().filter(|c| c.is_alphabetic()).count();
            if letters < lim.min_word.max(2) {
                return false;
            }
            if letters > 1 && run.iter().filter(|c| c.is_alphabetic()).all(|c| c.is_uppercase()) {
                return false;
            }
            if !lim.capitalized && run[0].is_uppercase() {
                return false;
            }
            let before = chars[a..p].iter().filter(|c| c.is_alphabetic()).count();
            let after = chars[p..b].iter().filter(|c| c.is_alphabetic()).count();
            before >= min_before && after >= min_after
        })
        .collect()
}

/// `heuristic_points` as first written (the right part rebuilt per point): the reference.
fn heuristic_ref(c: &[char]) -> Vec<usize> {
    let n = c.len();
    if n < 4 || !c.iter().all(|c| c.is_alphabetic()) {
        return vec![];
    }
    let v: Vec<bool> = c.iter().map(|&x| is_vowel(x)).collect();
    let mut out = vec![];
    for i in 1..n {
        let ok = if v[i - 1] && !v[i] {
            (i + 1 < n && v[i + 1]) || (i + 2 < n && onset_pair(c[i], c[i + 1]) && v[i + 2])
        } else if !v[i - 1] && !v[i] {
            i >= 2 && v[i - 2] && i + 1 < n && v[i + 1] && !onset_pair(c[i - 1], c[i]) && c[i - 1] != c[i] || (c[i - 1] == c[i] && i >= 2 && v[i - 2])
        } else {
            false
        };
        let right: String = c[i..].iter().collect();
        let core = right.strip_suffix("ed").or_else(|| right.strip_suffix("es")).or_else(|| right.strip_suffix('e')).unwrap_or(&right);
        if ok && core.chars().any(is_vowel) && core.len() > 1 && v[..i].iter().any(|x| *x) {
            out.push(i);
        }
    }
    out
}

#[test]
fn linear_limits_and_heuristic_match_the_reference() {
    let long = "hyphenation".repeat(40);
    let words = [
        "",
        "x",
        "''",
        "a'b'c",
        "cat",
        "happen",
        "hyphenation",
        "Typography's",
        "TYPOGRAPHY",
        "Typography",
        "typography’s",
        "'typography'",
        "“typography”,",
        "typography-composition",
        "don't",
        "rock'n'roll",
        "naïveté",
        "crème-brûlée",
        "Ünïcödé",
        "ÉTUDE",
        "strengths",
        "ee",
        "bed",
        "hopped",
        "rhythmed",
        "aeiouy",
        "xxyyzz",
        "bookkeeper",
        "ʼtwas",
        "mid-1990s",
        "twenty-one",
        "école",
        "Ålesund",
        "smørrebrød",
        "hopes",
        "hoped",
        "taed",
        "teeed",
        &long,
    ];
    for w in words {
        for min_word in [2, 5, 7] {
            for (after_first, before_last) in [(1, 1), (2, 2), (3, 2), (2, 4)] {
                for capitalized in [true, false] {
                    let lim = Limits { min_word, after_first, before_last, capitalized };
                    assert_eq!(hyphen_points(w, &lim), hyphen_points_ref(w, &lim), "{w:?} {lim:?}");
                }
            }
        }
        let c: Vec<char> = w.to_lowercase().chars().collect();
        assert_eq!(heuristic_points(&c), heuristic_ref(&c), "{w:?}");
    }
}

fn pl(w: &str) -> String {
    hyphenate_word_in(w, &Limits::default(), ProofLang::Pl)
}

#[cfg_attr(not(craft_proof_embed = "pl"), ignore = "needs the pl Language data (CRAFT_I18N_DIR; not in a CRAFT_PROOF_EMBED=en build)")]
#[test]
fn polish_heuristic_for_foreign_letters() {
    // Letters outside the Polish alphabet: the Polish syllable heuristic, digraphs kept whole.
    assert_eq!(word_breaks_in("Pöppelmann", ProofLang::Pl).1, Source::Heuristic);
    assert_eq!(pl("Pöppelmann"), "Pöp-pel-mann");
    assert_eq!(pl("Müllerowi"), "Mül-le-ro-wi");
    let c: Vec<char> = "kawiarnié".chars().collect();
    assert_eq!(heuristic_points_pl(&c), vec![2, 6], "ka-wiar-nié: `wi` and `ni` soften, `rn` splits after the sonorant");
    let c: Vec<char> = "szczérze".chars().collect();
    assert_eq!(heuristic_points_pl(&c), vec![5], "szczé-rze: `rz` stays whole");
}

/// The CPU time `f` takes on this thread, in seconds. On Linux it is the scheduler's count of the
/// time the thread actually ran, so the time it waits while other work on a busy machine has the
/// CPU is left out; elsewhere, wall-clock time.
fn cpu_cost(f: &mut impl FnMut()) -> f64 {
    let ran = || {
        let s = std::fs::read_to_string("/proc/thread-self/schedstat").ok()?;
        s.split_whitespace().next()?.parse::<u64>().ok()
    };
    let (t, before) = (std::time::Instant::now(), ran());
    f();
    match (before, ran()) {
        (Some(a), Some(b)) => b.saturating_sub(a) as f64 * 1e-9,
        _ => t.elapsed().as_secs_f64(),
    }
}

/// How much more `big` costs than `small`, for `big` an input `scale` times the size of `small`'s:
/// (small, big, big / small), ~`scale` when linear and ~`scale`² when quadratic. Each is the
/// cheapest of several runs after a warm-up, the runs alternating so a busy spell slows both sizes
/// alike; `small` is timed `scale` times over per run, so both timings are long against the clock's
/// resolution.
fn cost_ratio(scale: usize, mut small: impl FnMut(), mut big: impl FnMut()) -> (f64, f64, f64) {
    small();
    big();
    let mut small_scaled = || (0..scale).for_each(|_| small());
    let (mut t1, mut tk) = (f64::INFINITY, f64::INFINITY);
    for _ in 0..5 {
        t1 = t1.min(cpu_cost(&mut small_scaled) / scale as f64);
        tk = tk.min(cpu_cost(&mut big));
    }
    (t1, tk, tk / t1.max(1e-9))
}

/// Regression: hyphenating a long word is linear.
#[cfg_attr(not(craft_proof_data), ignore = "needs the Language data (CRAFT_I18N_DIR)")]
#[test]
fn hyphenating_a_long_word_is_linear() {
    // A word of n letters against one of 8n: linear ~8x the cost, the old rescans ~64x. One in
    // the pattern alphabet, one outside it (the syllable heuristic).
    let pattern = |k: usize| "hyphenation".repeat(k);
    let heuristic = |k: usize| "smørrebrød".repeat(k);
    // Each timing repeats the call so the shorter one is milliseconds, well above timer noise.
    let ratios: Vec<(String, f64)> = [(pattern as fn(usize) -> String, 40, 20, Source::Patterns), (heuristic, 400, 40, Source::Heuristic)]
        .into_iter()
        .map(|(word, copies, repeat, expected_source)| {
            let (small, big) = (word(copies), word(8 * copies));
            for input in [&small, &big] {
                assert_eq!(word_breaks(input).1, expected_source, "break source for an input of {} bytes", input.len());
            }
            let time = |w: &str| (0..repeat).for_each(|_| drop(points_for_run(w, &Limits::default(), ProofLang::En, false)));
            let (t1, t8, ratio) = cost_ratio(8, || time(&small), || time(&big));
            let what = format!("{}…: t(n) {t1:.4} s, t(8n) {t8:.4} s, ratio {ratio:.1}", word(1).chars().take(10).collect::<String>());
            eprintln!("{what}");
            (what, ratio)
        })
        .collect();
    for (what, ratio) in ratios {
        assert!(ratio < 24.0, "8x the letters, not linear: {what}");
    }
}

/// Regression: russian hyphenation and hyphenated output are linear.
#[test]
fn russian_hyphenation_and_hyphenated_output_are_linear() {
    // A Russian word breaks at every syllable: each break used to be checked against all the
    // earlier ones (#3657), and the hyphenated output searched every break for each char.
    let word = |k: usize| "мама".repeat(k);
    assert_eq!(word_breaks_in(&word(2), ProofLang::Ru).0, [2, 4, 6]);
    assert_eq!(hyphenate_word_in(&word(2), &Limits::default(), ProofLang::Ru), "ма-ма-ма-ма");
    // The breaks' rescan is a cheap one per break: it takes longer words to stand out.
    for (what, k, repeat, f) in [
        ("points", 1000, 3, (|w: &str| drop(points_for_run(w, &Limits::default(), ProofLang::Ru, false))) as fn(&str)),
        ("hyphenated", 400, 20, |w: &str| {
            let points = points_for_run(w, &Limits::default(), ProofLang::Ru, false);
            assert!(!points.is_empty(), "the timing case must exercise actual breaks");
            drop(hyphenated_output(w, points.into_iter().map(|at| Opportunity { at, suffix: Default::default() }).collect()));
        }),
    ] {
        let (small, big) = (word(k), word(8 * k));
        let time = |w: &str| (0..repeat).for_each(|_| f(w));
        let (t1, t8, ratio) = cost_ratio(8, || time(&small), || time(&big));
        eprintln!("{what}: t(n) {t1:.4} s, t(8n) {t8:.4} s, ratio {ratio:.1}");
        assert!(ratio < 24.0, "8x the letters, not linear: {what} {ratio:.1}");
    }
}

/// #9950: a Gujarati pack's patterns hyphenate no word, Gujarati or not; its exception words
/// still come before the akshara rules.
#[test]
fn gujarati_pack_patterns_fit_checks_script_and_exceptions() {
    let pats = Patterns::parse("1ક 1ત પુ-સ્ત-ક");
    let gu_word: Vec<char> = "પુસ્તક".chars().collect();
    assert!(!pack_patterns_fit(ProofLang::Gu, &pats, &gu_word));
    assert_eq!(indic_breaks(crate::indic::Script::Gujarati, Some(&pats), &gu_word), (vec![2, 5], Source::Dictionary));
    let en_word: Vec<char> = "hyphenation".chars().collect();
    assert!(!pack_patterns_fit(ProofLang::Gu, &pats, &en_word));
}

/// CodeRabbit on craft-libs#3905: a word with a joiner in a conjunct still reaches its pack's
/// exception word (here: no break at all), in Gujarati and Hindi.
#[test]
fn indic_pack_exceptions_reach_words_with_joiners() {
    for (lang, word) in [(ProofLang::Gu, "પુસ્\u{200D}તક"), (ProofLang::Hi, "पुस्\u{200D}तक")] {
        let pats = Patterns::parse(&format!("1ક 1क \\hyphenation{{{word}}}"));
        let core: Vec<char> = word.chars().collect();
        let script = crate::indic::Script::of(lang).unwrap();
        assert_eq!(indic_breaks(script, Some(&pats), &core), (vec![], Source::Dictionary), "{lang:?}");
    }
}

/// storytold/vectorcraft#4947: Gujarati text breaks between aksharas, within the paragraph's
/// limits, where it used to fall to the English rules and get no break at all; a Latin word in
/// a Gujarati run is still hyphenated as English.
#[test]
fn gujarati_breaks_between_aksharas_within_the_limits() {
    let lim = Limits::default();
    let gu = |w: &str| hyphenate_word_in(w, &lim, ProofLang::Gu);
    assert_eq!(gu("વિદ્યાર્થી"), "વિ-દ્યા-ર્થી", "a conjunct is never split");
    assert_eq!(word_breaks_in("વિદ્યાર્થી", ProofLang::Gu).1, Source::Rules);
    // A lone consonant at either end is fewer letters than `after_first`/`before_last` allow.
    assert_eq!(gu("અમદાવાદ"), "અમ-દા-વાદ");
    assert_eq!(gu("«ગુજરાતી»"), "«ગુ-જ-રા-તી»", "punctuation around the word");
    assert_eq!(gu("Typography"), hyphenate_word_in("Typography", &lim, ProofLang::En));
    // A joiner in a conjunct doesn't cut the word in two (each part then too short to break).
    assert_eq!(gu("પુસ્\u{200D}તક"), "પુ-સ્\u{200D}તક");
}

/// Hindi text breaks between Devanagari aksharas by the same rules, where it used to get no
/// break; a Latin word in a Hindi run is still hyphenated as English.
#[test]
fn hindi_breaks_between_aksharas_within_the_limits() {
    let lim = Limits::default();
    let hi = |w: &str| hyphenate_word_in(w, &lim, ProofLang::Hi);
    assert_eq!(hi("विद्यार्थी"), "वि-द्या-र्थी", "a conjunct is never split");
    assert_eq!(word_breaks_in("विद्यार्थी", ProofLang::Hi).1, Source::Rules);
    assert_eq!(hi("«विद्यार्थी»"), "«वि-द्या-र्थी»", "punctuation around the word");
    assert_eq!(hi("Typography"), hyphenate_word_in("Typography", &lim, ProofLang::En));
}

/// storytold/vectorcraft#4947: Marathi, a pack language (`mr`), breaks between aksharas as Hindi
/// does, within the paragraph's limits.
#[test]
fn marathi_breaks_between_aksharas() {
    let mr = ProofLang::from_tag(Some("mr-IN"));
    assert_eq!(hyphenate_word_in("महाराष्ट्र", &Limits::default(), mr), "महा-रा-ष्ट्र");
    assert_eq!(word_breaks_in("महाराष्ट्र", mr).1, Source::Rules);
}

/// storytold/vectorcraft#4947: the other Indic pack languages break between aksharas within the
/// paragraph's limits, where they used to fall to the English rules and get no break at all.
#[test]
fn indic_pack_languages_break_between_aksharas() {
    let cases = [
        ("bn-IN", "বিদ্যাল\u{09AF}\u{09BC}", "বি-দ্যা-ল\u{09AF}\u{09BC}"),
        ("as", "অসমী\u{09AF}\u{09BC}া", "অস-মী-\u{09AF}\u{09BC}া"),
        ("pa", "ਗੁਰਮੁਖੀ", "ਗੁ-ਰ-ਮੁ-ਖੀ"),
        ("or", "ବିଦ୍ୟାଳୟ", "ବି-ଦ୍ୟା-ଳୟ"),
        ("ta-IN", "தமிழ்நாடு", "தமிழ்-நா-டு"),
        ("te", "తెలుగు", "తె-లు-గు"),
        ("kn", "ಕನ್ನಡಿಗ", "ಕನ್ನ-ಡಿಗ"),
        ("ml", "മലയാളം", "മല-യാ-ളം"),
    ];
    for (tag, word, want) in cases {
        let lang = ProofLang::from_tag(Some(tag));
        assert_eq!(hyphenate_word_in(word, &Limits::default(), lang), want, "{tag}");
        assert_eq!(word_breaks_in(word, lang).1, Source::Rules, "{tag}");
    }
}
