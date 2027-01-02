//! `RawDevelopWords`: the RAW Develop workspace's words, and the labels of its panel, mixer and scope components.
//!
//! Naming rule for the component labels: a slider's field is named after the `RawDevelopSettings` field it edits;
//! section titles are `section_*`, Color Mixer tabs `mixer_*` and bands `band_*`, grading wheels `wheel_*`.

craft_ui::words! {
    /// The RAW Develop workspace's words, English by default (Photoshop's Camera Raw names). OK and Cancel are the
    /// dialog's common words.
    #[non_exhaustive]
    pub struct RawDevelopWords {
        /// The title's name while a raw is being opened.
        name: "rawDevelop.name" = "RAW Develop";
        /// The title's name of the filter.
        name_filter: "rawDevelop.nameFilter" = "RAW Develop Filter";
        /// The footer's Open button.
        open: "rawDevelop.open" = "Open";
        /// The footer's Done button.
        done: "rawDevelop.done" = "Done";
        /// The footer's Save Settings button.
        save_settings: "rawDevelop.saveSettings" = "Save Settings…";
        /// The footer's Load Settings button.
        load_settings: "rawDevelop.loadSettings" = "Load Settings…";
        /// The Before view's name and its history step's name.
        before: "rawDevelop.before" = "Before";
        /// The accessible name of the side column.
        settings: "rawDevelop.settings" = "Settings";
        /// The history step of Auto and the Auto button.
        auto: "rawDevelop.auto" = "Auto";
        /// The history step of Load Settings.
        load_step: "rawDevelop.loadStep" = "Load Settings";
        /// The "…" button and the settings menu it opens.
        more_settings: "rawDevelop.moreSettings" = "More image settings";
        /// The history step of Reset to Open.
        reset_to_open: "rawDevelop.resetToOpen" = "Reset to Open";
        /// The history step of Reset to Default.
        reset_to_default: "rawDevelop.resetToDefault" = "Reset to Default";
        /// The history step of Apply Previous Settings.
        apply_previous: "rawDevelop.applyPrevious" = "Apply Previous Settings";
        /// The history step of Paste Edit Settings.
        paste_settings: "rawDevelop.pasteSettings" = "Paste Edit Settings";
        /// The Synchronize window's title and the history step of its OK.
        sync_title: "rawDevelop.syncTitle" = "Synchronize";
        /// The Copy Edit Settings window's title.
        copy_title: "rawDevelop.copyTitle" = "Copy Edit Settings";
        /// The Copy Edit Settings window's accept button.
        copy: "rawDevelop.copy" = "Copy";
        /// The Synchronize window's button that ticks every group.
        check_all: "rawDevelop.checkAll" = "Check All";
        /// The Synchronize window's button that unticks every group.
        check_none: "rawDevelop.checkNone" = "Check None";
        /// The Subset list of the Synchronize and Copy Edit Settings windows.
        subset: "rawDevelop.subset" = "Subset";
        /// The Subset entry that ticks every group.
        subset_all: "rawDevelop.subsetAll" = "All";
        /// The Subset entry that ticks the groups the shown raw has edits in.
        subset_modified: "rawDevelop.subsetModified" = "Modified";
        /// The Subset entry that ticks the groups that start ticked.
        subset_default: "rawDevelop.subsetDefault" = "Default";
        /// The Subset entry that unticks every group.
        subset_none: "rawDevelop.subsetNone" = "None";
        /// The Subset entry shown for any other pick of groups.
        subset_custom: "rawDevelop.subsetCustom" = "Custom Subset";
        /// The accessible name of the list of groups in the Synchronize and Copy Edit Settings windows.
        groups: "rawDevelop.groups" = "Settings groups";
        /// The note beside a group RAW Develop has no settings for yet.
        not_yet: "rawDevelop.notYet" = "Not in RAW Develop yet";
        /// The announcement once the shown raw's settings are copied.
        copied: "rawDevelop.copied" = "Edit settings copied";
        /// The Profile group.
        group_profile: "rawDevelop.groupProfile" = "Profile";
        /// The High Dynamic Range group.
        group_hdr: "rawDevelop.groupHdr" = "High Dynamic Range";
        /// The Optics group.
        group_optics: "rawDevelop.groupOptics" = "Optics";
        /// The Lens Blur group.
        group_lens_blur: "rawDevelop.groupLensBlur" = "Lens Blur";
        /// The Process Version group.
        group_process_version: "rawDevelop.groupProcessVersion" = "Process Version";
        /// The Crop & Geometry group.
        group_crop_geometry: "rawDevelop.groupCropGeometry" = "Crop & Geometry";
        /// The Remove group.
        group_remove: "rawDevelop.groupRemove" = "Remove";
        /// The Masking group.
        group_masking: "rawDevelop.groupMasking" = "Masking";
        /// The accessible name of the filmstrip.
        filmstrip: "rawDevelop.filmstrip" = "Raw files";
        /// The tip of the edited dot on a filmstrip tile.
        edited: "rawDevelop.edited" = "Edited";
        /// The title's subject with one raw selected; `{name}` the raw shown, `{n}` its place in the filmstrip, `{count}`
        /// how many raws the filmstrip holds.
        title_place: template "rawDevelop.titlePlace" = "{name} ({n} of {count})";
        /// The title's subject with several raws selected; `{name}` the raw shown, `{k}` how many are selected,
        /// `{count}` how many raws the filmstrip holds.
        title_selected: template "rawDevelop.titleSelected" = "{name} ({k}/{count} Selected)";
        /// The announcement when the selection in the filmstrip changes; `{k}` how many raws are selected, `{count}`
        /// how many the filmstrip holds.
        selected_count: template "rawDevelop.selectedCount" = "{k} of {count} selected";
        /// The accessible name of the clipping overlay.
        clipping: "rawDevelop.clipping" = "Clipping";
        /// The accessible name of the color sampler marks and of the Color Sampler tool's readouts.
        samplers: "rawDevelop.samplers" = "Color samplers";
        /// The accessible name of the scope.
        scope: "rawDevelop.scope" = "Scope";
        /// The note under the canvas; `{n}` the milliseconds the develop took.
        preview_ms: template "rawDevelop.previewMs" = "Preview {n} ms";
        /// The note under the canvas; `{n}` the milliseconds, `{backend}` what developed it.
        preview_ms_backend: template "rawDevelop.previewMsBackend" = "Preview {n} ms, {backend}";
        /// A color sampler's readout; `{n}` its number, `{r}`, `{g}`, `{b}` the 8-bit channels.
        sampler_readout: template "rawDevelop.samplerReadout" = "#{n}  R {r}  G {g}  B {b}";
        /// A color sampler's Lab readout; `{n}` its number, `{l}`, `{a}`, `{b}` the Lab values.
        sampler_readout_lab: template "rawDevelop.samplerReadoutLab" = "#{n}  L {l}  a {a}  b {b}";
        /// The Float action of the scope strip.
        float: "rawDevelop.float" = "Float";
        /// The Dock action of the floating scope.
        dock: "rawDevelop.dock" = "Dock";
        /// The photo info under the histogram: the ISO speed; `{n}` the speed.
        photo_iso: template "rawDevelop.photoIso" = "ISO {n}";
        /// The photo info: a zoom's focal range with the focal length used, in millimetres; `{short}` and `{long}` the
        /// ends of the range, `{focal}` the focal length used.
        photo_lens: template "rawDevelop.photoLens" = "{short}-{long}@{focal} mm";
        /// The photo info: the focal length used, of a lens without a range; `{focal}` the millimetres.
        photo_focal_length: template "rawDevelop.photoFocalLength" = "{focal} mm";
        /// The photo info: the aperture; `{n}` the f-number.
        photo_aperture: template "rawDevelop.photoAperture" = "f/{n}";
        /// The photo info: a shutter speed that is one second over a whole number; `{n}` that number.
        photo_shutter: template "rawDevelop.photoShutter" = "1/{n}s";
        /// The photo info: any other shutter speed; `{n}` the seconds.
        photo_shutter_seconds: template "rawDevelop.photoShutterSeconds" = "{n}s";
        /// The Demosaic select's name.
        demosaic: "rawDevelop.demosaic" = "Demosaic";
        /// The AHD demosaic.
        demosaic_ahd: "rawDevelop.demosaicAhd" = "AHD";
        /// The MHC demosaic.
        demosaic_mhc: "rawDevelop.demosaicMhc" = "MHC";
        /// The bilinear demosaic.
        demosaic_bilinear: "rawDevelop.demosaicBilinear" = "Bilinear";
        /// The Light section's title.
        section_light: "rawDevelop.sectionLight" = "Light";
        /// The Color section's title.
        section_color: "rawDevelop.sectionColor" = "Color";
        /// The Effects section's title.
        section_effects: "rawDevelop.sectionEffects" = "Effects";
        /// The Curve section's title.
        section_curve: "rawDevelop.sectionCurve" = "Curve";
        /// The Color Mixer section's title.
        section_color_mixer: "rawDevelop.sectionColorMixer" = "Color Mixer";
        /// The Color Grading section's title.
        section_color_grading: "rawDevelop.sectionColorGrading" = "Color Grading";
        /// The Detail section's title.
        section_detail: "rawDevelop.sectionDetail" = "Detail";
        /// The Calibration section's title.
        section_calibration: "rawDevelop.sectionCalibration" = "Calibration";
        /// The temperature slider.
        temperature: "rawDevelop.temperature" = "Temperature";
        /// The tint slider.
        tint: "rawDevelop.tint" = "Tint";
        /// The exposure slider.
        exposure: "rawDevelop.exposure" = "Exposure";
        /// The contrast slider.
        contrast: "rawDevelop.contrast" = "Contrast";
        /// The highlights slider.
        highlights: "rawDevelop.highlights" = "Highlights";
        /// The shadows slider.
        shadows: "rawDevelop.shadows" = "Shadows";
        /// The whites slider.
        whites: "rawDevelop.whites" = "Whites";
        /// The blacks slider.
        blacks: "rawDevelop.blacks" = "Blacks";
        /// The texture slider.
        texture: "rawDevelop.texture" = "Texture";
        /// The clarity slider.
        clarity: "rawDevelop.clarity" = "Clarity";
        /// The dehaze slider.
        dehaze: "rawDevelop.dehaze" = "Dehaze";
        /// The vibrance slider.
        vibrance: "rawDevelop.vibrance" = "Vibrance";
        /// The saturation slider.
        saturation: "rawDevelop.saturation" = "Saturation";
        /// The curve highlights slider.
        curve_highlights: "rawDevelop.curveHighlights" = "Highlights";
        /// The curve lights slider.
        curve_lights: "rawDevelop.curveLights" = "Lights";
        /// The curve darks slider.
        curve_darks: "rawDevelop.curveDarks" = "Darks";
        /// The curve shadows slider.
        curve_shadows: "rawDevelop.curveShadows" = "Shadows";
        /// The curve's split between the shadows and darks regions.
        curve_shadow_split: "rawDevelop.curveShadowSplit" = "Shadow Split";
        /// The curve's split between the darks and lights regions.
        curve_midtone_split: "rawDevelop.curveMidtoneSplit" = "Midtone Split";
        /// The curve's split between the lights and highlights regions.
        curve_highlight_split: "rawDevelop.curveHighlightSplit" = "Highlight Split";
        /// The sharpen amount slider.
        sharpen_amount: "rawDevelop.sharpenAmount" = "Sharpening";
        /// The sharpen radius slider.
        sharpen_radius: "rawDevelop.sharpenRadius" = "Radius";
        /// The sharpen detail slider.
        sharpen_detail: "rawDevelop.sharpenDetail" = "Detail";
        /// The sharpen masking slider.
        sharpen_masking: "rawDevelop.sharpenMasking" = "Masking";
        /// The noise luminance slider.
        noise_luminance: "rawDevelop.noiseLuminance" = "Noise Reduction";
        /// The noise luminance detail slider.
        noise_luminance_detail: "rawDevelop.noiseLuminanceDetail" = "Luminance Detail";
        /// The noise color slider.
        noise_color: "rawDevelop.noiseColor" = "Color Noise Reduction";
        /// The noise color detail slider.
        noise_color_detail: "rawDevelop.noiseColorDetail" = "Color Detail";
        /// The grain amount slider.
        grain_amount: "rawDevelop.grainAmount" = "Grain";
        /// The grain size slider.
        grain_size: "rawDevelop.grainSize" = "Grain Size";
        /// The grain roughness slider.
        grain_roughness: "rawDevelop.grainRoughness" = "Grain Roughness";
        /// The vignette amount slider.
        vignette_amount: "rawDevelop.vignetteAmount" = "Vignette";
        /// The vignette midpoint slider.
        vignette_midpoint: "rawDevelop.vignetteMidpoint" = "Midpoint";
        /// The vignette roundness slider.
        vignette_roundness: "rawDevelop.vignetteRoundness" = "Roundness";
        /// The vignette feather slider.
        vignette_feather: "rawDevelop.vignetteFeather" = "Feather";
        /// The vignette highlights slider.
        vignette_highlights: "rawDevelop.vignetteHighlights" = "Vignette Highlights";
        /// The vignette style select's name.
        vignette_style: "rawDevelop.vignetteStyle" = "Style";
        /// The highlight priority vignette style.
        highlight_priority: "rawDevelop.highlightPriority" = "Highlight Priority";
        /// The color priority vignette style.
        color_priority: "rawDevelop.colorPriority" = "Color Priority";
        /// The paint overlay vignette style.
        paint_overlay: "rawDevelop.paintOverlay" = "Paint Overlay";
        /// The Color Mixer's Hue tab.
        mixer_hue: "rawDevelop.mixerHue" = "Hue";
        /// The Color Mixer's Saturation tab.
        mixer_saturation: "rawDevelop.mixerSaturation" = "Saturation";
        /// The Color Mixer's Luminance tab.
        mixer_luminance: "rawDevelop.mixerLuminance" = "Luminance";
        /// The Reds band.
        band_reds: "rawDevelop.bandReds" = "Reds";
        /// The Oranges band.
        band_oranges: "rawDevelop.bandOranges" = "Oranges";
        /// The Yellows band.
        band_yellows: "rawDevelop.bandYellows" = "Yellows";
        /// The Greens band.
        band_greens: "rawDevelop.bandGreens" = "Greens";
        /// The Aquas band.
        band_aquas: "rawDevelop.bandAquas" = "Aquas";
        /// The Blues band.
        band_blues: "rawDevelop.bandBlues" = "Blues";
        /// The Purples band.
        band_purples: "rawDevelop.bandPurples" = "Purples";
        /// The Magentas band.
        band_magentas: "rawDevelop.bandMagentas" = "Magentas";
        /// The shadows grading wheel.
        wheel_shadows: "rawDevelop.wheelShadows" = "Shadows";
        /// The midtones grading wheel.
        wheel_midtones: "rawDevelop.wheelMidtones" = "Midtones";
        /// The highlights grading wheel.
        wheel_highlights: "rawDevelop.wheelHighlights" = "Highlights";
        /// The global grading wheel.
        wheel_global: "rawDevelop.wheelGlobal" = "Global";
        /// The grade blending slider.
        blending: "rawDevelop.blending" = "Blending";
        /// The grade balance slider.
        balance: "rawDevelop.balance" = "Balance";
        /// The calibration shadows tint slider.
        shadow_tint: "rawDevelop.shadowTint" = "Shadows Tint";
        /// The calibration hue sliders' name; `{primary}` is the primary.
        calibration_hue: template "rawDevelop.calibrationHue" = "{primary} Primary Hue";
        /// The calibration saturation sliders' name; `{primary}` is the primary.
        calibration_sat: template "rawDevelop.calibrationSat" = "{primary} Primary Saturation";
        /// The red primary.
        primary_red: "rawDevelop.primaryRed" = "Red";
        /// The green primary.
        primary_green: "rawDevelop.primaryGreen" = "Green";
        /// The blue primary.
        primary_blue: "rawDevelop.primaryBlue" = "Blue";
        /// The accessible name of the filmstrip's right-click menu.
        filmstrip_menu: "rawDevelop.filmstripMenu" = "Filmstrip";
        /// The submenu of the rating commands.
        set_rating: "rawDevelop.setRating" = "Set Rating";
        /// The submenu of the label commands.
        set_label: "rawDevelop.setLabel" = "Set Label";
        /// The submenu of the filmstrip's orientations.
        filmstrip_orientation: "rawDevelop.filmstripOrientation" = "Filmstrip Orientation";
        /// The red label.
        label_select: "rawDevelop.labelSelect" = "Select";
        /// The yellow label.
        label_second: "rawDevelop.labelSecond" = "Second";
        /// The green label.
        label_approved: "rawDevelop.labelApproved" = "Approved";
        /// The blue label.
        label_review: "rawDevelop.labelReview" = "Review";
        /// The purple label.
        label_to_do: "rawDevelop.labelToDo" = "To Do";
        /// The filter's toggle of the photos without a label.
        no_label: "rawDevelop.noLabel" = "No Label";
        /// A rejected photo's mark and the filter's toggle of rejected photos.
        rejected: "rawDevelop.rejected" = "Rejected";
        /// The star bar's trash button.
        mark_delete: "rawDevelop.markDelete" = "Mark for Deletion";
        /// A photo's deletion mark and the filter's toggle of marked photos.
        marked_delete: "rawDevelop.markedDelete" = "Marked for Deletion";
        /// The star bar's stars under the preview.
        star_rating: "rawDevelop.starRating" = "Star Rating";
        /// The grid view's button, and the grid's accessible name.
        grid_view: "rawDevelop.gridView" = "Grid View";
        /// The grid view's size slider.
        thumbnail_size: "rawDevelop.thumbnailSize" = "Thumbnail Size";
        /// What the grid or the filmstrip shows when the filter hides every photo.
        none_shown: "rawDevelop.noneShown" = "No photos match the filter";
        /// The sort select.
        sort_by: "rawDevelop.sortBy" = "Sort By";
        /// The sort's Reverse Order check box.
        sort_reverse: "rawDevelop.sortReverse" = "Reverse Order";
        /// Sorted in the order opened.
        sort_added: "rawDevelop.sortAdded" = "Added Order";
        /// Sorted by capture date.
        sort_capture_date: "rawDevelop.sortCaptureDate" = "Capture Date";
        /// Sorted by file name.
        sort_file_name: "rawDevelop.sortFileName" = "File Name";
        /// Sorted by file type.
        sort_file_type: "rawDevelop.sortFileType" = "File Type";
        /// Sorted by pixel dimensions.
        sort_pixel_dimensions: "rawDevelop.sortPixelDimensions" = "Pixel Dimensions";
        /// Sorted by aspect ratio.
        sort_aspect_ratio: "rawDevelop.sortAspectRatio" = "Aspect Ratio";
        /// Sorted by star rating.
        sort_rating: "rawDevelop.sortRating" = "Star Rating";
        /// Sorted by colour label.
        sort_label: "rawDevelop.sortLabel" = "Color Label";
        /// Sorted by aperture.
        sort_aperture: "rawDevelop.sortAperture" = "Aperture";
        /// Sorted by focal length.
        sort_focal_length: "rawDevelop.sortFocalLength" = "Focal Length";
        /// Sorted by shutter speed.
        sort_shutter_speed: "rawDevelop.sortShutterSpeed" = "Shutter Speed";
        /// Sorted by ISO speed.
        sort_iso: "rawDevelop.sortIso" = "ISO Speed";
        /// The filter button, which shows the filter row.
        filter: "rawDevelop.filter" = "Filter";
        /// The filter's rating comparison select.
        filter_rating: "rawDevelop.filterRating" = "Rating";
        /// The filter's stars.
        filter_stars: "rawDevelop.filterStars" = "Filter Stars";
        /// The rating comparison: at least the stars.
        rating_at_least: "rawDevelop.ratingAtLeast" = "At Least";
        /// The rating comparison: exactly the stars.
        rating_exactly: "rawDevelop.ratingExactly" = "Exactly";
        /// The rating comparison: at most the stars.
        rating_at_most: "rawDevelop.ratingAtMost" = "At Most";
        /// The filter's date select.
        filter_date: "rawDevelop.filterDate" = "Date";
        /// The filter's file type select.
        filter_type: "rawDevelop.filterType" = "Type";
        /// The filter's camera select.
        filter_camera: "rawDevelop.filterCamera" = "Camera";
        /// The filter's lens select.
        filter_lens: "rawDevelop.filterLens" = "Lens";
        /// A filter select's entry that filters nothing.
        filter_any: "rawDevelop.filterAny" = "All";
    }
}
