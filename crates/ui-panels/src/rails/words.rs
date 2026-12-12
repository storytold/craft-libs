//! Built-in words of the rails family.

craft_ui::words! {
    /// The words of the rails family; each id is `<type>.<name>`.
    pub struct RailWords {
        tools: "toolRail.name" = "Tools";
        drawer_title: "toolbarDrawer.title" = "Edit Toolbar";
        drawer_search: "toolbarDrawer.search" = "Search Tools";
        drawer_tools: "toolbarDrawer.allTools" = "All Tools";
        drawer_hint: "toolbarDrawer.hint" = "Drag tools to or from the toolbar.";
        drawer_close: "toolbarDrawer.close" = "Close";
        drawer_restore: "toolbarDrawer.restore" = "Restore Defaults";
        on_toolbar: "toolbarDrawer.onToolbar" = "On toolbar";
        on_toolbar_tip: "toolbarDrawer.onToolbarTip" = "This tool is already on the toolbar. To remove it, drag it from the toolbar into this list.";
        on_toolbar_grouped_tip: "toolbarDrawer.onToolbarGroupedTip" = "This tool is already on the toolbar, grouped with other tools. To remove it, close this drawer, pick the tool from its group on the toolbar, then reopen the drawer and drag the tool's button into this list.";
        tear_off: "toolRail.tearOff" = "Tear Off Group";
        drawer_menu: "toolbarDrawer.menu" = "Drawer Menu";
    }
}
