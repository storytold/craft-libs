//! The paper catalogue the print dialogs of the Craft apps share, so an application keeps no
//! table of its own. Ported unchanged from pdfcraft's `crates/print/src/settings.rs`
//! (storytold/pdfcraft#3869), so pdfcraft can re-export it from here (storytold/craft-libs#4859).

/// Common paper sizes (points, portrait).
///
/// The Japanese sheets are the JIS sizes (JIS P 0138 defines the B series), which Japanese
/// printing uses: JIS B4 257 × 364 mm and JIS B5 182 × 257 mm are not the ISO 216 B sheets
/// (250 × 353 mm and 176 × 250 mm), which are listed next to them unqualified. はがき and
/// 往復はがき, the 長形 and 角形 envelopes and 四六判 are the sizes of Japanese office and book
/// printing.
pub const PAPERS: [(&str, (f64, f64)); 35] = [
    ("US Letter", (612.0, 792.0)),
    ("US Legal", (612.0, 1008.0)),
    ("Tabloid", (792.0, 1224.0)),
    ("A3", (841.89, 1190.55)),
    ("A4", (595.28, 841.89)),
    ("A5", (419.53, 595.28)),
    ("A6", (297.64, 419.53)),
    ("B4", (708.66, 1000.63)),
    ("B5", (498.90, 708.66)),
    ("B4 (JIS)", (728.50, 1031.81)),
    ("B5 (JIS)", (515.91, 728.50)),
    ("B6 (JIS)", (362.83, 515.91)),
    ("Japanese Postcard", (283.46, 419.53)),
    ("Japanese Double Postcard", (419.53, 566.93)),
    ("Japanese Envelope #3", (340.16, 666.14)),
    ("Japanese Envelope #4", (255.12, 581.10)),
    ("Kaku #2", (680.31, 941.10)),
    ("Kaku #3", (612.28, 785.20)),
    ("Yonroku-ban", (360.0, 532.91)),
    ("ARCH A (9 x 12 in)", (648.0, 864.0)),
    ("ARCH B (12 x 18 in)", (864.0, 1296.0)),
    ("ARCH C (18 x 24 in)", (1296.0, 1728.0)),
    ("ARCH D (24 x 36 in)", (1728.0, 2592.0)),
    ("ARCH E1 (30 x 42 in)", (2160.0, 3024.0)),
    ("ARCH E (36 x 48 in)", (2592.0, 3456.0)),
    ("ANSI C (17 x 22 in)", (1224.0, 1584.0)),
    ("ANSI D (22 x 34 in)", (1584.0, 2448.0)),
    ("ANSI E (34 x 44 in)", (2448.0, 3168.0)),
    ("A2", (1190.55, 1683.78)),
    ("A1", (1683.78, 2383.94)),
    ("A0", (2383.94, 3370.39)),
    ("4 x 6 in label (101.6 x 152.4 mm)", (288.0, 432.0)),
    ("US #10 Envelope (4.125 x 9.5 in)", (297.0, 684.0)),
    ("Folio (8.5 x 13 in)", (612.0, 936.0)),
    ("F4 (210 x 330 mm)", (595.28, 935.43)),
];

/// `PAPERS` index of the 4 × 6 in shipping label.
pub const LABEL_PAPER: usize = 31;

/// The CUPS media name for `PAPERS[index]`, so the spooler feeds the sheet the PDF was laid out
/// on rather than the queue's default; `None` only past the end of `PAPERS`. The common sizes
/// use their PPD keywords (`w288h432` is the usual 4×6 label, `Env10` the US #10 envelope).
/// The rest use PWG 5101.1 names (ARCH E1 is its `wide-format` size), spelled exactly as the
/// spec and the IANA registry have them: a driverless printer may take only the names it
/// advertises. They carry their dimensions, so CUPS feeds the PPD size of those dimensions
/// whatever the driver calls it (`ARCHD`, `AnsiD`) (#3752).
///
/// The Japanese sheets keep the names Japanese queues take: the JIS B series by its PPD names
/// (JIS P 0138 defines the B series, and those PPD keywords are the JIS sheets, not the ISO
/// ones), and the papers without one as `Custom.<width>x<height>mm`, the form CUPS documents
/// and the system's media lookup recognises. The 4 × 6 shipping label keeps `w288h432`, the
/// path that works today.
pub fn cups_media(index: usize) -> Option<&'static str> {
    Some(match PAPERS.get(index)?.0 {
        "US Letter" => "Letter",
        "US Legal" => "Legal",
        "Tabloid" => "Tabloid",
        "A3" => "A3",
        "A4" => "A4",
        "A5" => "A5",
        "A6" => "iso_a6_105x148mm",
        "B4 (JIS)" => "B4",
        "B5 (JIS)" => "B5",
        "B6 (JIS)" => "B6",
        "B4" => "Custom.250x353mm",
        "B5" => "Custom.176x250mm",
        "Japanese Postcard" => "Custom.100x148mm",
        "Japanese Double Postcard" => "Custom.148x200mm",
        "Japanese Envelope #3" => "Custom.120x235mm",
        "Japanese Envelope #4" => "Custom.90x205mm",
        "Kaku #2" => "Custom.240x332mm",
        "Kaku #3" => "Custom.216x277mm",
        "Yonroku-ban" => "Custom.127x188mm",
        "ARCH A (9 x 12 in)" => "na_arch-a_9x12in",
        "ARCH B (12 x 18 in)" => "na_arch-b_12x18in",
        "ARCH C (18 x 24 in)" => "na_arch-c_18x24in",
        "ARCH D (24 x 36 in)" => "na_arch-d_24x36in",
        "ARCH E1 (30 x 42 in)" => "na_wide-format_30x42in",
        "ARCH E (36 x 48 in)" => "na_arch-e_36x48in",
        "ANSI C (17 x 22 in)" => "na_c_17x22in",
        "ANSI D (22 x 34 in)" => "na_d_22x34in",
        "ANSI E (34 x 44 in)" => "na_e_34x44in",
        "A2" => "iso_a2_420x594mm",
        "A1" => "iso_a1_594x841mm",
        "A0" => "iso_a0_841x1189mm",
        "US #10 Envelope (4.125 x 9.5 in)" => "Env10",
        "Folio (8.5 x 13 in)" => "na_foolscap_8.5x13in",
        "F4 (210 x 330 mm)" => "om_folio_210x330mm",
        _ if index == LABEL_PAPER => "w288h432",
        // A size added to PAPERS without a name here: its tests fail, and meanwhile the queue's
        // paper stands, as it did for every size before #1583.
        _ => return None,
    })
}

/// The job option that feeds `PAPERS[index]` (`media`, see [`cups_media`]), for the Print
/// dialog's jobs and `doc_print`'s alike.
pub fn media_option(index: usize) -> Option<(String, String)> {
    cups_media(index).map(|m| ("media".to_string(), m.to_string()))
}

/// Format custom dimensions in points as a CUPS custom media string (e.g. `Custom.300x500`).
pub fn custom_media(size: (f64, f64)) -> String {
    let format_dim = |d: f64| {
        if (d.round() - d).abs() < 1e-4 {
            format!("{:.0}", d.round())
        } else {
            let s = format!("{d:.2}");
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        }
    };
    format!("Custom.{}x{}", format_dim(size.0), format_dim(size.1))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use craft_ui::testing::trial;

    /// Every sheet the dialogs offer can be asked of a CUPS queue, and the one name that is not
    /// in the match, the 4 × 6 shipping label, keeps the `w288h432` path that works today.
    #[trial]
    fn every_paper_has_a_cups_media_name_or_is_the_shipping_label() {
        for (index, (label, _)) in PAPERS.iter().enumerate() {
            if index == LABEL_PAPER {
                assert_eq!(cups_media(index), Some("w288h432"), "{label} keeps the 4 x 6 label's media name");
            } else {
                assert!(cups_media(index).is_some(), "{label} (index {index}) has no CUPS media name");
            }
        }
        assert_eq!(cups_media(PAPERS.len()), None, "past the end of the catalogue no paper is named");
    }

    /// The Japanese sheets keep the names a Japanese queue takes: the JIS B sizes by their PPD
    /// keywords, the rest as the `Custom.<width>x<height>mm` form the media lookup recognises.
    #[trial]
    fn japanese_papers_keep_the_names_japanese_queues_take() {
        let expected = [
            ("B4", "Custom.250x353mm"),
            ("B5", "Custom.176x250mm"),
            ("B4 (JIS)", "B4"),
            ("B5 (JIS)", "B5"),
            ("B6 (JIS)", "B6"),
            ("Japanese Postcard", "Custom.100x148mm"),
            ("Japanese Double Postcard", "Custom.148x200mm"),
            ("Japanese Envelope #3", "Custom.120x235mm"),
            ("Japanese Envelope #4", "Custom.90x205mm"),
            ("Kaku #2", "Custom.240x332mm"),
            ("Kaku #3", "Custom.216x277mm"),
            ("Yonroku-ban", "Custom.127x188mm"),
        ];
        for (label, media) in expected {
            let index = PAPERS.iter().position(|(name, _)| *name == label);
            assert!(index.is_some(), "{label} is in the catalogue");
            assert_eq!(index.and_then(cups_media), Some(media), "{label} maps to the media name its queues take");
        }
    }

    /// The label index points at the 4 × 6 in shipping label, as a 2:3 sheet of 288 × 432 points.
    #[trial]
    fn label_paper_is_the_four_by_six_in_shipping_label() {
        let (label, (width, height)) = PAPERS[LABEL_PAPER];
        assert!(label.contains("4 x 6 in label"), "{LABEL_PAPER} is the shipping label, not {label}");
        assert_eq!((width, height), (288.0, 432.0), "the label's sides are 4 x 6 in");
        assert_eq!(media_option(LABEL_PAPER), Some(("media".to_string(), "w288h432".to_string())));
    }

    /// Custom sizes keep whole points whole and drop trailing zeros, as CUPS reads them.
    #[trial]
    fn custom_media_names_the_size_in_points() {
        assert_eq!(custom_media((300.0, 500.0)), "Custom.300x500");
        assert_eq!(custom_media((300.0, 500.5)), "Custom.300x500.5");
        assert_eq!(custom_media((298.75, 421.25)), "Custom.298.75x421.25");
    }
}
