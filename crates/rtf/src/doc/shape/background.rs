//! The page's background colour (`\background`, Word's Page Color): the fill of a shape.

use craft_wordmodel::{Document, Rgb};

use super::ShapeSt;
use crate::doc::reader::Reader;
use crate::doc::state::Dest;

impl Reader {
    /// The words that open the background's groups, `{\*\background{\shp{\*\shpinst …}}}`: true
    /// for one read here. The groups are read as a shape's description from the outermost on.
    pub(in crate::doc) fn background_word(&mut self, w: &str) -> bool {
        let depth = self.depth();
        match (w, self.shape.as_deref_mut()) {
            ("background", None) if self.boxes_on && self.overflow == 0 && self.st.dest == Dest::Body => self.st.dest = Dest::ShpInst,
            ("shp", None) if self.st.dest == Dest::ShpInst => {
                self.shape = Some(Box::new(ShapeSt { shp_depth: depth, background: true, ..Default::default() }));
            }
            ("shpinst", Some(s)) if self.st.dest == Dest::ShpInst && s.inst_depth.is_none() => s.inst_depth = Some(depth),
            _ => return false,
        }
        true
    }

    /// A group is about to close: when it describes the background's shape, its fill is the page's
    /// colour, and no shape is left to put in the text.
    pub(in crate::doc) fn finish_background(&mut self) {
        if self.st.dest != Dest::ShpInst || !self.closes_shape_inst() {
            return;
        }
        if let Some(s) = self.shape.as_deref_mut().filter(|s| s.background) {
            let props = std::mem::take(&mut s.props);
            self.page_color = props.fill.filter(|_| props.filled != Some(false));
        }
    }
}

/// The document words that state the page's colour, as Word writes them: the fill of a shape of no
/// size (a colour property is `0x00BBGGRR`), and `\viewbksp1`, which shows it.
pub(in crate::doc) fn words(doc: &Document) -> String {
    let Some(Rgb(r, g, b)) = doc.settings.page_color else { return String::new() };
    let color = u32::from_le_bytes([r, g, b, 0]);
    let props: String = [("shapeType", 1), ("fillColor", color), ("fFilled", 1), ("fLine", 0), ("bWMode", 9), ("fBackground", 1)]
        .iter()
        .map(|(name, v)| format!("{{\\sp{{\\sn {name}}}{{\\sv {v}}}}}"))
        .collect();
    let place =
        "\\shpleft0\\shptop0\\shpright0\\shpbottom0\\shpfhdr0\\shpbxmargin\\shpbxignore\\shpbymargin\\shpbyignore\\shpwr0\\shpwrk0\\shpfblwtxt1";
    format!("\\viewbksp1{{\\*\\background{{\\shp{{\\*\\shpinst{place}{props}}}}}}}\n")
}

#[cfg(test)]
mod tests {
    use craft_wordmodel::StoryRef;

    use super::*;
    use crate::doc::{export, import};

    /// A file with `background` as its background and "Text" as its text.
    fn page(background: &str) -> Document {
        import(format!(r"{{\rtf1\viewbksp1{{\*\background{background}}}Text\par}}").as_bytes()).unwrap()
    }

    fn shape(props: &str) -> String {
        format!(r"{{\shp{{\*\shpinst\shpleft0\shpright0\shpwr0{{\sp{{\sn shapeType}}{{\sv 1}}}}{props}}}}}")
    }

    fn prop(name: &str, value: &str) -> String {
        format!(r"{{\sp{{\sn {name}}}{{\sv {value}}}}}")
    }

    #[test]
    fn the_page_color_is_read_and_adds_nothing_to_the_text() {
        // `fillColor` is 0x00BBGGRR; Word 2007 adds the theme colour in a group of its own.
        let d = page(&shape(&prop("fillColor", r"5296274{\*\hsv \caccentthree}")));
        assert_eq!(d.settings.page_color, Some(Rgb(0x92, 0xD0, 0x50)));
        assert_eq!(d.plain_text(StoryRef::Body).trim(), "Text");
        assert!(d.body.iter().filter_map(|b| b.as_para()).all(|p| p.objects.is_empty()));
    }

    #[test]
    fn a_background_without_a_fill_has_no_color() {
        assert_eq!(page(&shape(&(prop("fillColor", "255") + &prop("fFilled", "0")))).settings.page_color, None);
        assert_eq!(page(&shape("")).settings.page_color, None);
    }

    #[test]
    fn a_shape_in_the_text_is_not_the_background() {
        let d = import(format!(r"{{\rtf1 Text{}\par}}", shape(&prop("fillColor", "255"))).as_bytes()).unwrap();
        assert_eq!(d.settings.page_color, None);
        assert_eq!(d.body.iter().filter_map(|b| b.as_para()).map(|p| p.objects.len()).sum::<usize>(), 1);
    }

    #[test]
    fn the_page_color_survives_saving() {
        let mut d = Document::from_text("Text");
        d.settings.page_color = Some(Rgb(1, 20, 255));
        let saved = import(export(&d).as_bytes()).unwrap();
        assert_eq!(saved.settings.page_color, d.settings.page_color);
        assert_eq!(saved.plain_text(StoryRef::Body).trim(), "Text");
    }

    #[test]
    fn damaged_backgrounds_leave_the_text() {
        for background in
            [r"{\shp{\shp{\*\shpinst{\shp", r"\shpinst{\shp}{\*\shpinst{\shptxt inner\par}}", r"{\*\shpinst{\sp{\sn fillColor}{\sv 5}}}\pict\par"]
        {
            let braces = "}".repeat(background.matches('{').count().saturating_sub(background.matches('}').count()));
            let d = page(&format!("{background}{braces}"));
            assert_eq!(d.plain_text(StoryRef::Body).trim(), "Text", "{background}");
            assert!(import(format!(r"{{\rtf1 Text\par{{\*\background{background}").as_bytes()).is_ok());
        }
    }
}
