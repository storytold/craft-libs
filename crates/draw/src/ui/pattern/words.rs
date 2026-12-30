//! The pattern fill editor's words, English by default (Photoshop's and PowerPoint's, no colons).

craft_ui::words! {
    /// The words of [`PatternFillEditor`](super::PatternFillEditor) and [`PatternFillDialog`](super::PatternFillDialog).
    pub struct PatternWords {
        title: "patternFill.title" = "Pattern Fill";
        pattern: "patternFill.pattern" = "Pattern";
        no_patterns: "patternFill.noPatterns" = "No patterns";
        new_preset: "patternFill.newPreset" = "Create a new preset from this pattern";
        snap_to_origin: "patternFill.snapToOrigin" = "Snap to Origin";
        angle: "patternFill.angle" = "Angle";
        angle_tip: "patternFill.angleTip" = "Rotate the pattern";
        scale: "patternFill.scale" = "Scale";
        scale_tip: "patternFill.scaleTip" = "Set the pattern scaling";
        link: "patternFill.link" = "Link with Layer";
        foreground: "patternFill.foreground" = "Foreground";
        background: "patternFill.background" = "Background";
    }
}
