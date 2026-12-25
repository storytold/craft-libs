//! The words of the Brush Preset picker (`brushPresets.*`).

craft_ui::words! {
    /// The Brush Preset picker's words, English by default. Templates take `{name}` and `{size}`.
    pub struct BrushPresetWords {
        /// The picker's popover and its closed field, for AccessKit.
        picker: "brushPresets.picker" = "Brush Preset picker";
        /// The Size row's label and field name.
        size: "brushPresets.size" = "Size";
        /// The button left of Size that sets a sampled tip's own size back: its name and tooltip.
        restore_size: "brushPresets.restoreSize" = "Restore to original size";
        /// The Hardness slider's label.
        hardness: "brushPresets.hardness" = "Hardness";
        /// The tip's angle and roundness widget, for AccessKit.
        tip: "brushPresets.tip" = "Tip angle and roundness";
        /// The tip's angle and roundness widget's tooltip.
        tip_tooltip: "brushPresets.tipTooltip" = "Set the brush angle and roundness";
        /// The Size field's and slider's tooltip.
        size_tooltip: "brushPresets.sizeTooltip" = "Set the diameter for the primary brush and scale the dual brush";
        /// The Hardness field's and slider's tooltip.
        hardness_tooltip: "brushPresets.hardnessTooltip" = "Set the brush hardness";
        /// The Brush Settings button's name and tooltip.
        settings: "brushPresets.settings" = "Brush Settings…";
        /// The New Brush Preset button's tooltip.
        new_preset_tooltip: "brushPresets.newPresetTooltip" = "Create a new preset from this brush";
        /// The New Brush Preset button's name.
        new_preset: "brushPresets.newPreset" = "New Brush Preset";
        /// The gear button's name and tooltip.
        options: "brushPresets.options" = "Brush Preset Options";
        /// Gear menu: New Brush Preset….
        menu_new: "brushPresets.menuNew" = "New Brush Preset…";
        /// Gear menu: rename the current preset.
        menu_rename: "brushPresets.menuRename" = "Rename Brush…";
        /// Gear menu: delete the current preset.
        menu_delete: "brushPresets.menuDelete" = "Delete Brush…";
        /// Why Rename Brush… and Delete Brush… are disabled.
        no_current: "brushPresets.noCurrent" = "No brush preset is selected";
        /// Gear menu: the name part box.
        part_name: "brushPresets.partName" = "Brush Name";
        /// Gear menu: the stroke part box.
        part_stroke: "brushPresets.partStroke" = "Brush Stroke";
        /// Gear menu: the tip part box.
        part_tip: "brushPresets.partTip" = "Brush Tip";
        /// Gear menu: the search field box.
        search_bar: "brushPresets.searchBar" = "Show Search Bar";
        /// Gear menu: the recent row box.
        recent_row: "brushPresets.recentRow" = "Show Recent Brushes";
        /// The row of recently used presets under the search field, for AccessKit.
        recent: "brushPresets.recent" = "Recent brushes";
        /// Gear menu: Import Brushes….
        menu_import: "brushPresets.menuImport" = "Import Brushes…";
        /// An entry of the recent row, named with the tool it was used in: its tooltip.
        recent_entry: template "brushPresets.recentEntry" = "{name} ({tool})";
        /// A preset's accessible name: "{name}, {size}".
        preset_size: template "brushPresets.presetSize" = "{name}, {size}";
    }
}
