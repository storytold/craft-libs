//! Unicode pairs in the info group ([RTF 1.9.1] Unicode in RTF): `\upr` holds the ANSI form of a group and
//! `\ud` its Unicode form; the Unicode one is read, the ANSI one is left out.

use super::*;

#[test]
fn the_unicode_side_of_a_upr_pair_in_the_info_group_is_read_and_the_ansi_side_is_left_out() {
    // The pair wrapped around an entry, and inside it.
    for rtf in [
        br"{\rtf1\ansi{\info{\upr{\title Plain}{\*\ud{\title Uni\u8364?}}}{\author Ann}}Body\par}".as_slice(),
        br"{\rtf1\ansi{\info{\title {\upr{Plain}{\*\ud{Uni\u8364?}}}}{\author Ann}}Body\par}",
    ] {
        let doc = import(rtf).unwrap();
        assert_eq!(doc.core.title, "Uni\u{20ac}", "{rtf:?}");
        assert_eq!(doc.core.creator, "Ann", "{rtf:?}");
        assert_eq!(doc.plain_text(craft_wordmodel::StoryRef::Body).trim(), "Body", "{rtf:?}");
    }
}
