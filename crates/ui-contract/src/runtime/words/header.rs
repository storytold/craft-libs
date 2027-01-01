//! `HeaderWords`: the words of a collection's header row.

craft_ui::words! {
    /// The words of the header row. A header whose column gives no tooltip (`ColumnSpec::tip`) shows one sentence for
    /// each thing the pointer does to it: `sort` when the column sorts, `move_column` when it moves and `resize` when
    /// it resizes, in that order, and no tooltip when it does none of them.
    pub struct HeaderWords {
        sort: "table.headerSort" = "Click to sort.";
        move_column: "table.headerMove" = "Drag to move the column.";
        resize: "table.headerResize" = "Drag its edge to resize it.";
        /// The name of a column's resize grip when the column has no header text: a list/lane divider.
        divider: "table.columnDivider" = "Column divider";
    }
}

impl HeaderWords {
    /// The tooltip of a header cell whose column sorts, moves and resizes as the flags say, or `None` when it does none.
    pub(crate) fn tip(&self, sortable: bool, movable: bool, resizable: bool) -> Option<crate::runtime::env::Label> {
        let parts: Vec<&str> = [(sortable, &self.sort), (movable, &self.move_column), (resizable, &self.resize)]
            .into_iter()
            .filter(|(on, _)| *on)
            .map(|(_, word)| word.as_str())
            .collect();
        (!parts.is_empty()).then(|| parts.join(" ").into())
    }
}
