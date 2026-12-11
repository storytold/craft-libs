//! List numbering and number styles.

use super::lists::{ListMarker, ListParagraph, NumberPunctuation, NumberStyle, autonum, markers};
use craft_ui::testing::trial;

// 1. 2. then a bullet at level 0 restarts; a level-1 run between level-0 numbers keeps them counting; empty paragraphs neither show nor count.
#[trial]
fn numbers_count_per_level_and_restart_after_an_outer_unnumbered_paragraph() {
    let number = |start| ListMarker::Number { style: NumberStyle::Arabic, start, punctuation: NumberPunctuation::Period };
    let mut empty = ListParagraph::new(0, Some(number(1)));
    empty.empty = true;
    let paragraphs = [
        ListParagraph::new(0, Some(number(1))),
        ListParagraph::new(1, Some(number(1))),
        ListParagraph::new(1, Some(number(1))),
        empty,
        ListParagraph::new(0, Some(number(1))),
        ListParagraph::new(0, Some(ListMarker::Bullet("•".into()))),
        ListParagraph::new(0, Some(number(5))),
        ListParagraph::new(0, None),
        ListParagraph::new(0, Some(number(1))),
    ];
    let shown = [Some("1."), Some("1."), Some("2."), None, Some("2."), Some("•"), Some("5."), None, Some("1.")];
    assert_eq!(markers(&paragraphs).iter().map(Option::as_deref).collect::<Vec<_>>(), shown);
}

#[trial]
fn autonum_formats() {
    assert_eq!(autonum("arabicParenBoth", 1), format!("({})", autonum("arabicPlain", 1)));
    assert_eq!(autonum("arabicParenR", 2), format!("{})", autonum("arabicPlain", 2)));
    assert_eq!(autonum("arabicPeriod", 3), format!("{}.", autonum("arabicPlain", 3)));
    assert_ne!(autonum("romanUcPeriod", 4), autonum("romanLcPeriod", 4));
    let bounded = autonum("alphaUcPeriod", u32::MAX);
    assert_eq!(bounded, autonum("alphaUcPeriod", 26 * 50 + (u32::MAX - 1) % 26 + 1));
    assert_ne!(bounded, u32::MAX.to_string() + ".");
}

#[trial]
fn autonumber_schemes_follow_powerpoint() {
    let ten = autonum("ea1ChsPlain", 10);
    assert!(autonum("ea1ChsPlain", 11).starts_with(&ten));
    assert!(autonum("ea1ChsPlain", 20).ends_with(&ten));
    assert_ne!(autonum("ea1ChsPlain", 105), autonum("ea1JpnPlain", 105));
    assert_eq!(autonum("ea1ChsPlain", 105).chars().nth(2), autonum("ea1ChsPlain", 101).chars().nth(2));
    assert_eq!(autonum("ea1ChsPlain", 105).chars().last(), autonum("ea1ChsPlain", 5).chars().last());
    assert_eq!(autonum("ea1ChsPeriod", 21), autonum("ea1ChtPeriod", 21));
    assert_eq!(autonum("ea1JpnKorPeriod", 13), autonum("ea1JpnChsDbPeriod", 13));
    assert_eq!(autonum("ea1ChsPeriod", 10).chars().last(), autonum("arabicDbPeriod", 13).chars().last());
    assert_ne!(autonum("ea1ChsPeriod", 10).chars().last(), autonum("arabicPeriod", 10).chars().last());
    for (scheme, zero) in [("arabicDbPlain", '０'), ("thaiNumPlain", '๐'), ("hindiNumPlain", '०')] {
        for n in [0, 10, 13, 105] {
            let digits: String = autonum(scheme, n).chars().filter_map(|c| char::from_u32('0' as u32 + c as u32 - zero as u32)).collect();
            assert_eq!(digits, n.to_string());
        }
    }
    for (scheme, alphabet) in [
        ("thaiAlphaPlain", "กขคงจฉชซฌญฎฏฐฑฒณดตถทธนบปผฝพฟภมยรลวศษสหฬอฮ"),
        ("hindiAlphaPlain", "अआइईउऊऋएऐओऔ"),
        ("hindiAlpha1Plain", "कखगघङचछजझञटठडढणतथदधनपफबभमयरलवशषसह"),
        ("hebrew2Plain", "אבגדהוזחטיכלמנסעפצקרשת"),
        ("arabic1Plain", "ابتثجحخدذرزسشصضطظعغفقكلمنهوي"),
        ("arabic2Plain", "ابجدهوزحطيكلمنسعفصقرشتثخذضظغ"),
    ] {
        let count = alphabet.chars().count() as u32;
        let actual: String = (1..=count).flat_map(|n| autonum(scheme, n).chars().collect::<Vec<_>>()).collect();
        assert_eq!(actual, alphabet);
        let first = autonum(scheme, 1);
        let repeated = autonum(scheme, count + 1);
        assert!(repeated.starts_with(&first) && repeated.ends_with(&first));
        assert!(repeated.len() > first.len());
    }
    assert_ne!(autonum("arabic1Minus", 10), autonum("arabic2Minus", 10));
    assert_eq!(autonum("hebrew2Minus", 1).chars().last(), autonum("arabic2Minus", 1).chars().last());
    assert_ne!(autonum("hebrew2Minus", 1), autonum("hebrew2Period", 1));
    assert!(autonum("thaiAlphaPeriod", 1).ends_with(&autonum("thaiAlphaPeriod", 0)));
    assert_eq!(autonum("circleNumWdWhitePlain", 13), autonum("circleNumWdWhitePlain", 3));
    assert_eq!(autonum("circleNumWdBlackPlain", 12), autonum("circleNumWdBlackPlain", 2));
    assert_eq!(autonum("circleNumDbPlain", u32::MAX), autonum("circleNumDbPlain", 20));
    assert_ne!(autonum("circleNumDbPlain", 13), autonum("circleNumWdWhitePlain", 13));
}
