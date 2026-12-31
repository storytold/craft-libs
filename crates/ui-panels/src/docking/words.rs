//! Built-in words of the docking family.

craft_ui::words! {
    /// The words of the dock's handles and chrome.
    pub struct DockWords {
        resize: "splitter.resize" = "Resize panels";
        /// The name of a pair's fold button while its second pane is folded. `{pane}` stands for the pane's name.
        show_pane: template "splitter.show" = "Show {pane}";
        /// The name of a pair's fold button while its second pane shows. `{pane}` stands for the pane's name.
        hide_pane: template "splitter.hide" = "Hide {pane}";
        /// The name of the dock area for assistive technology.
        panels: "dockRoot.panels" = "Panels";
        resize_window: "floatingGroup.resize" = "Resize panel window";
        /// The name of a group's drag bar and top border. `{name}` stands for the label of the panel the group shows.
        move_group: template "dockGroup.move" = "Move tab group";
        /// The name of a column bar. `{name}` stands for the labels of the panels the column's groups show, joined
        /// by ", ".
        move_column: template "dockColumn.move" = "Move panel column";
        collapse_column: "dockColumn.collapse" = "Collapse column to icons";
        expand_column: "dockColumn.expand" = "Expand column";
        /// The double arrow of a stepped column at one step, which widens it to two.
        two_steps: "dockColumn.twoSteps" = "Show in two columns";
        /// The double arrow of a stepped column at more than one step, which narrows it to one.
        one_step: "dockColumn.oneStep" = "Show in one column";
        move_window: "floatingGroup.move" = "Move panel window";
        close_window: "floatingGroup.close" = "Close panel window";
        /// The tooltip and accessible name of the panel-menu button.
        panel_menu: "dockGroup.panelMenu" = "Panel Menu";
        /// The tooltip of a panel's tab that its command gives no hint: what a click on it does.
        panel_tab: template "dockGroup.panelTab" = "Click to show {panel}";
        /// The tooltip and accessible name of the Float button in a flyout's header.
        float_panel: "dockGroup.float" = "Float";
        /// The tooltip and accessible name of the double arrow in a flyout's header.
        collapse_panel: "dockGroup.collapse" = "Collapse panel to icon";
        /// The tooltip and accessible name of the corner mark of a group whose tab strip is hidden.
        show_tabs: "dockGroup.showTabs" = "Show Tabs";
        /// The name of the close button in a titled group's header.
        close_panel: template "dockGroup.closePanel" = "Close {name}";

        /// The name of the workspace switcher's select.
        choose_workspace: "workspaceSwitcher.choose" = "Choose a workspace";
        /// The name of the switcher's command menu.
        workspace_menu: "workspaceSwitcher.menu" = "Workspace";

        // PaneArea
        /// The name of a pane's menu.
        pane_menu: "paneArea.menu" = "Pane options";
    }
}
