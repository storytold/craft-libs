//! Comment dates written to RTF (storytold/wordcraft#7204): `\atndate` holds a DTTM number, the
//! form of revision dates, not the `\yr\mo\dy` words of the information group. Written by hand
//! from the RTF specification's "Comments (Annotations)" and "Revision Marks".

use super::*;

fn commented(date: &str) -> Vec<u8> {
    format!(
        r"{{\rtf1\ansi \pard Before {{\*\atrfstart 7}}marked{{\*\atrfend 7}}{{\*\atnid AK}}{{\*\atnauthor Ada Kline}}\chatn{{\*\annotation{{\*\atnref 7}}{{\*\atndate {date}}}\pard Remark\par}} after.\par}}"
    )
    .into_bytes()
}

fn dates(doc: &Document) -> Vec<String> {
    doc.comments.values().map(|c| c.date.clone()).collect()
}

/// The text of the `\atndate` group of an exported document.
fn atndate(rtf: &str) -> &str {
    let rest = rtf.split_once("{\\*\\atndate ").map(|(_, r)| r).unwrap_or_else(|| panic!("no comment date in {rtf}"));
    rest.split_once('}').map_or(rest, |(d, _)| d)
}

#[test]
fn a_comment_date_is_written_as_a_dttm_number() {
    // A Sunday and a Friday: a Friday's weekday bits make the 32-bit pattern negative.
    for (words, iso) in [(r"\yr2020\mo3\dy1\hr12\min0", "2020-03-01T12:00:00Z"), (r"\yr2024\mo3\dy15\hr10\min30", "2024-03-15T10:30:00Z")] {
        let doc = import(&commented(words)).unwrap();
        assert_eq!(dates(&doc), [iso]);
        let rtf = export(&doc);
        let written = atndate(&rtf);
        let n: i32 = written.parse().unwrap_or_else(|_| panic!("{written:?} is not a number"));
        assert_eq!(dttm_to_iso(n as u32).as_deref(), Some(iso), "{written}");
        assert_eq!(dates(&import(rtf.as_bytes()).unwrap()), [iso], "{rtf}");
    }
}

#[test]
fn a_comment_date_number_is_read_signed_or_unsigned() {
    let dttm = iso_to_dttm("2024-03-15T10:30").unwrap();
    assert!(dttm > i32::MAX as u32);
    for text in [dttm.to_string(), (dttm as i32).to_string()] {
        assert_eq!(dates(&import(&commented(&text)).unwrap()), ["2024-03-15T10:30:00Z"], "{text}");
    }
}
