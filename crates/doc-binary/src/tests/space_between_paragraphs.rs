//! Whether the spaces of two neighbouring paragraphs add up or the larger one counts
//! (`fDontUseHTMLParagraphAutoSpacing`, [MS-DOC] §2.7.13).

use craft_wordmodel::Document;

use super::{StructSpec, struct_doc, structured_spec};
use crate::{read, write};

/// Does a file with these document properties add the spaces up?
fn sums(dop: Vec<u8>) -> bool {
    let spec = StructSpec { extra_pairs: vec![(31, dop)], ..structured_spec("A\rB\r", 4) };
    read(&struct_doc(&spec)).expect("opens").settings.sum_paragraph_spacing
}

#[test]
fn the_document_properties_say_whether_paragraph_spaces_add_up() {
    let mut dop = vec![0u8; 544];
    assert!(!sums(dop.clone()));
    dop[512] = 0b1111_1011;
    assert!(!sums(dop.clone()), "the other options of that byte don't matter");
    dop[512] = 0b0000_0100;
    assert!(sums(dop));
    // Word 97 had no such option, and always added the spaces up.
    assert!(sums(vec![0u8; 500]));
}

#[test]
fn a_saved_doc_file_keeps_how_paragraph_spaces_join() {
    for sum in [false, true] {
        let mut d = Document::from_text("A\nB");
        d.settings.sum_paragraph_spacing = sum;
        assert_eq!(read(&write(&d).expect("saves")).expect("opens").settings.sum_paragraph_spacing, sum);
    }
}

/// A reader takes the document properties for those of the version the FIB names ([MS-DOC] §2.7.1):
/// only from Word 2000's (0x00D9) on do they have the option.
#[test]
fn a_saved_doc_file_says_it_has_the_option() {
    let file = write(&Document::from_text("A")).expect("saves");
    let cfb = craft_cfb::CompoundFile::open(&file).expect("a compound file");
    let word = cfb.read_path("WordDocument").expect("the text stream");
    let u16_at = |at: usize| usize::from(u16::from_le_bytes([word[at], word[at + 1]]));
    let csw_new = 0x9A + u16_at(0x98) * 8;
    assert_eq!((u16_at(0x98), u16_at(csw_new), u16_at(csw_new + 2)), (0x6C, 2, 0xD9));
}
