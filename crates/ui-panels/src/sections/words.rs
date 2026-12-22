//! Built-in words of the sections family.

craft_ui::words! {
    /// The words of title rows and the footer bar; each id is prefixed by its type.
    pub struct SectionWords {
        close: "sections.titleRowClose" = "Close";
        menu: template "sections.titleRowMenuOf" = "{title} menu";
        restore: template "sections.restoreDefaultsOf" = "Restore {title} defaults";
        float: "sections.titleRowFloat" = "Float";
        gate: "sections.titleRowGate" = "Enable";
        footer: "sections.footerBarActions" = "Actions";
    }
}

impl SectionWords {
    /// The name of the header menu button of the section or pane titled `title`: "Output maps menu". Each header's
    /// menu has its own name, which starts with the title the header shows.
    pub fn menu_of(&self, title: &str) -> String {
        self.menu.fill(&[("title", title)])
    }

    /// The name of the button that restores the defaults of the section titled `title`: "Restore Stencil defaults".
    /// An app's reset in a section's controls takes it, so each section's reset has its own name.
    pub fn restore_of(&self, title: &str) -> String {
        self.restore.fill(&[("title", title)])
    }
}

// Reorderable sections.
craft_ui::words! {
    /// The words of the reorderable sections; each id is prefixed by its type.
    pub struct ReorderableWords {
        moved: template "sections.reorderableMoved" = "{title} moved to position {position} of {count}";
    }
}
