//! [`AdjustWords`]: one word table for every adjustment editor, so the editors share Preserve
//! Luminosity, Reds and Hue.
//!
//! One word per English text: the Photo Filter presets Red, Yellow and the rest, Posterize's
//! Levels and Lab's Lightness reuse the channel and panel words. US spelling; Photoshop's words and
//! capitalisation. Templates take `{key}` (a key name from the platform's shortcut words, Cmd or
//! Ctrl, Shift).

craft_ui::words! {
    /// The words of the adjustment editors, in the installed language unless set.
    pub struct AdjustWords {
        // Channels and the Channel select (Levels, Curves).
        channel: "adjust.channel" = "Channel";
        rgb: "adjust.rgb" = "RGB";
        cmyk: "adjust.cmyk" = "CMYK";
        red: "adjust.red" = "Red";
        green: "adjust.green" = "Green";
        blue: "adjust.blue" = "Blue";
        cyan: "adjust.cyan" = "Cyan";
        magenta: "adjust.magenta" = "Magenta";
        yellow: "adjust.yellow" = "Yellow";
        black: "adjust.black" = "Black";
        lab_a: "adjust.labA" = "a";
        lab_b: "adjust.labB" = "b";
        gray: "adjust.gray" = "Gray";
        /// The Levels panel's Auto button.
        auto: "adjust.auto" = "Auto";
        /// The Levels panel's button that asks the host for its Auto options.
        auto_options: "adjust.autoOptions" = "Options…";
        /// The Levels panel's group name (AccessKit) and Posterize's slider.
        levels: "adjust.levels" = "Levels";
        /// The Curves panel's group name (AccessKit).
        curves: "adjust.curves" = "Curves";

        // Point pickers (Levels, Curves).
        eyedroppers: "adjust.eyedroppers" = "Eyedroppers";
        set_black_point: "adjust.setBlackPoint" = "Set Black Point";
        set_gray_point: "adjust.setGrayPoint" = "Set Neutral Gray Point";
        set_white_point: "adjust.setWhitePoint" = "Set White Point";
        unavailable_mode: "adjust.unavailableMode" = "Unavailable in this color mode";

        // Curves.
        show: "adjust.show" = "Show";
        grid_quarters: "adjust.gridQuarters" = "4x4 grid";
        grid_tenths: "adjust.gridTenths" = "10x10 grid";
        channel_overlays: "adjust.channelOverlays" = "Channel Overlays";
        baseline: "adjust.baseline" = "Baseline";
        intersection_line: "adjust.intersectionLine" = "Intersection Line";
        edit_points: "adjust.editPoints" = "Edit points to modify the curve";
        draw_curve: "adjust.drawCurve" = "Draw to modify the curve";
        smooth: "adjust.smooth" = "Smooth";
        smooth_tip: "adjust.smoothTip" = "Smooth the curve values";
        points_hint: template "adjust.pointsHint" = "Click to add a point · drag off or {key}-click or Delete to remove";
        pencil_hint: template "adjust.pencilHint" = "Drag to draw the curve · {key}-click draws a straight line";

        // Slider tables.
        brightness: "adjust.brightness" = "Brightness";
        contrast: "adjust.contrast" = "Contrast";
        use_legacy: "adjust.useLegacy" = "Use Legacy";
        clip_to_sdr: "adjust.clipToSdr" = "Clip to SDR";
        exposure: "adjust.exposure" = "Exposure";
        offset: "adjust.offset" = "Offset";
        gamma_correction: "adjust.gammaCorrection" = "Gamma Correction";
        vibrance: "adjust.vibrance" = "Vibrance";
        saturation: "adjust.saturation" = "Saturation";
        range_tip: template "adjust.rangeTip" = "Minimum: {min}, Maximum: {max}";
        threshold_level: "adjust.thresholdLevel" = "Threshold Level";
        histogram: "adjust.histogram" = "Histogram";

        // Color Balance.
        tone: "adjust.tone" = "Tone";
        shadows: "adjust.shadows" = "Shadows";
        midtones: "adjust.midtones" = "Midtones";
        highlights: "adjust.highlights" = "Highlights";
        preserve_luminosity: "adjust.preserveLuminosity" = "Preserve Luminosity";
        /// The Color Balance rows' captions: the two ends of each slider, in the translator's order.
        cyan_red: "adjust.cyanRed" = "Cyan · Red";
        magenta_green: "adjust.magentaGreen" = "Magenta · Green";
        yellow_blue: "adjust.yellowBlue" = "Yellow · Blue";

        // Colour ranges (Hue/Saturation, Black & White, Selective Color).
        master: "adjust.master" = "Master";
        range: "adjust.range" = "Range";
        reds: "adjust.reds" = "Reds";
        yellows: "adjust.yellows" = "Yellows";
        greens: "adjust.greens" = "Greens";
        cyans: "adjust.cyans" = "Cyans";
        blues: "adjust.blues" = "Blues";
        magentas: "adjust.magentas" = "Magentas";
        whites: "adjust.whites" = "Whites";
        neutrals: "adjust.neutrals" = "Neutrals";
        blacks: "adjust.blacks" = "Blacks";

        // Hue/Saturation.
        hue: "adjust.hue" = "Hue";
        /// The Hue/Saturation editor's group name (AccessKit).
        hue_saturation: "adjust.hueSaturation" = "Hue/Saturation";
        lightness: "adjust.lightness" = "Lightness";
        colorize: "adjust.colorize" = "Colorize";
        spectrum_before: "adjust.spectrumBefore" = "Hue spectrum, before";
        spectrum_after: "adjust.spectrumAfter" = "Hue spectrum, after";
        range_start: "adjust.rangeStart" = "Range start";
        full_start: "adjust.fullStart" = "Fully affected start";
        full_end: "adjust.fullEnd" = "Fully affected end";
        range_end: "adjust.rangeEnd" = "Range end";
        /// The degrees readout under the spectrum bars: the range's outer start, inner start, inner
        /// end and outer end, "{a} / {b}  ·  {c} \\ {d}".
        range_readout: template "adjust.rangeReadout" = "{a} / {b}  ·  {c} \\ {d}";
        /// The centre of the range shown, where its Hue moves it: "0° / 30°".
        range_centre_moved: template "adjust.rangeCentreMoved" = "{from} / {to}";
        /// The one swatch Colorize shows: what it makes of a mid grey.
        colorize_color: "adjust.colorizeColor" = "Colorize Color";

        // Black & White.
        /// The Black & White editor's group name (AccessKit).
        black_white: "adjust.blackWhite" = "Black & White";
        tint: "adjust.tint" = "Tint";
        tint_color: "adjust.tintColor" = "Tint Color";
        default_button: "adjust.default" = "Default";

        // Photo Filter.
        filter: "adjust.filter" = "Filter";
        color: "adjust.color" = "Color";
        filter_color: "adjust.filterColor" = "Filter Color";
        density: "adjust.density" = "Density";
        /// Photo Filter's checkbox in the dialog, in sentence case as the reference application writes it there; Color
        /// Balance and the Properties panel keep `preserve_luminosity`.
        photo_filter_preserve_luminosity: "adjust.photoFilterPreserveLuminosity" = "Preserve luminosity";
        custom: "adjust.custom" = "Custom";
        warming_85: "adjust.warming85" = "Warming Filter (85)";
        warming_lba: "adjust.warmingLba" = "Warming Filter (LBA)";
        warming_81: "adjust.warming81" = "Warming Filter (81)";
        cooling_80: "adjust.cooling80" = "Cooling Filter (80)";
        cooling_lbb: "adjust.coolingLbb" = "Cooling Filter (LBB)";
        cooling_82: "adjust.cooling82" = "Cooling Filter (82)";
        orange: "adjust.orange" = "Orange";
        violet: "adjust.violet" = "Violet";
        sepia: "adjust.sepia" = "Sepia";
        deep_red: "adjust.deepRed" = "Deep Red";
        deep_blue: "adjust.deepBlue" = "Deep Blue";
        deep_emerald: "adjust.deepEmerald" = "Deep Emerald";
        deep_yellow: "adjust.deepYellow" = "Deep Yellow";
        underwater: "adjust.underwater" = "Underwater";
        /// Photo Filter's words in the Properties panel, which writes its captions with a colon and names its swatch
        /// after the adjustment; the dialog keeps `filter`, `color`, `density` and `filter_color`.
        photo_filter_filter: "adjust.photoFilterFilter" = "Filter:";
        photo_filter_color: "adjust.photoFilterColor" = "Color:";
        photo_filter_density: "adjust.photoFilterDensity" = "Density:";
        photo_filter_swatch: "adjust.photoFilterSwatch" = "Photo Filter Color";
        /// The percent sign a Properties row writes after its number field.
        percent_sign: "adjust.percentSign" = "%";

        // Channel Mixer.
        /// The Channel Mixer editor's group name (AccessKit).
        channel_mixer: "adjust.channelMixer" = "Channel Mixer";
        output_channel: "adjust.outputChannel" = "Output Channel";
        total: "adjust.total" = "Total";
        /// A non-negative number with its sign, "+{n}"; the Total readout writes it before the percent.
        plus: template "adjust.plus" = "+{n}";
        /// The Total readout's accessible value above 100 %: "{value}, over 100 percent".
        total_over: template "adjust.totalOver" = "{value}, over 100 percent";
        constant: "adjust.constant" = "Constant";
        monochrome: "adjust.monochrome" = "Monochrome";

        // Selective Color.
        /// The Selective Color editor's group name (AccessKit).
        selective_color: "adjust.selectiveColor" = "Selective Color";
        colors: "adjust.colors" = "Colors";
        relative: "adjust.relative" = "Relative";
        absolute: "adjust.absolute" = "Absolute";
        /// The Relative and Absolute radios' group name (AccessKit).
        relative_absolute: "adjust.relativeAbsolute" = "Relative / Absolute";

        // The Adjustments panel's titles the editors above lack.
        light: "adjust.light" = "Light";
        brightness_contrast: "adjust.brightnessContrast" = "Brightness/Contrast";
        /// The Vibrance adjustment's title, as the layer it makes is named; `vibrance` is its slider.
        color_vibrance: "adjust.colorVibrance" = "Color and vibrance";
        clarity_dehaze: "adjust.clarityDehaze" = "Clarity and dehaze";
        grain: "adjust.grain" = "Grain";
        color_balance: "adjust.colorBalance" = "Color Balance";
        photo_filter: "adjust.photoFilter" = "Photo Filter";
        invert: "adjust.invert" = "Invert";
        posterize: "adjust.posterize" = "Posterize";
        threshold: "adjust.threshold" = "Threshold";
        gradient_map: "adjust.gradientMap" = "Gradient Map";
        color_lookup: "adjust.colorLookup" = "Color Lookup";
        /// The Adjustments panel's tooltip on a disabled button: the kind's title and why it can't be used now.
        disabled_reason: template "adjust.disabledReason" = "{name}: {reason}";
    }
}
