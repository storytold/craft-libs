// Functions that name every variant that holds the enum, or that do not look inside one.

enum Row {
    Separator,
    Item(Entry),
    Keyed(String, Box<Row>),
    Submenu(Vec<Self>),
    // A function that takes a row holds none.
    Checked(fn(&Row) -> bool),
    Made(Box<dyn Fn(u32) -> Row>),
}

enum Step {
    One(u32),
    Two(u32),
}

fn every_one_is_named(row: &Row) -> bool {
    match row {
        Row::Keyed(_, row) => every_one_is_named(row),
        Row::Submenu(rows) => rows.iter().all(every_one_is_named),
        _ => true,
    }
}

fn one_is_passed_over_by_its_name(row: &Row) -> bool {
    match row {
        Row::Keyed(_, row) => one_is_passed_over_by_its_name(row),
        Row::Submenu(_) => false,
        _ => true,
    }
}

fn one_is_kept_in_a_local(row: &Row) -> bool {
    match row {
        Row::Keyed(_, row) => one_is_kept_in_a_local(row),
        group @ (Row::Submenu(_) | Row::Separator) => shows(group),
        _ => true,
    }
}

fn one_is_named_before_the_match(row: &Row) -> bool {
    if let Row::Submenu(rows) = row {
        return rows.is_empty();
    }
    match row {
        Row::Keyed(_, row) => one_is_named_before_the_match(row),
        _ => true,
    }
}

fn one_is_named_in_a_macro(row: &Row) -> bool {
    if matches!(row, Row::Submenu(rows) if rows.is_empty()) {
        return false;
    }
    match row {
        Row::Keyed(_, row) => one_is_named_in_a_macro(row),
        _ => true,
    }
}

fn no_arm_takes_the_rest(row: &Row) -> bool {
    match row {
        Row::Keyed(_, row) => no_arm_takes_the_rest(row),
        Row::Separator | Row::Item(_) | Row::Submenu(_) | Row::Checked(_) | Row::Made(_) => true,
    }
}

fn nothing_is_called_again(row: &Row) -> bool {
    match row {
        Row::Keyed(key, _) => key.is_empty(),
        _ => true,
    }
}

fn the_enum_holds_no_other(step: &Step) -> u32 {
    match step {
        Step::One(left) => the_enum_holds_no_other(&Step::Two(*left)),
        _ => 0,
    }
}

impl Row {
    // The entry has a method of the same name.
    fn is_separator(&self) -> bool {
        match self {
            Self::Item(entry) => entry.is_separator(),
            Self::Keyed(..) => false,
            _ => true,
        }
    }

    fn wide(&self) -> bool {
        match self {
            Self::Keyed(_, row) => wide(row) || Entry::wide(row),
            _ => true,
        }
    }

    // The text beside the row has a method of the same name, and so has the list of rows.
    fn len(&self) -> usize {
        match self {
            Self::Keyed(key, _) => key.len(),
            Self::Submenu(rows) => rows.len(),
            _ => 1,
        }
    }
}

enum Nested {
    Text(String),
    Keyed(String, Box<Nested>),
    Group(Vec<Nested>),
}

impl Nested {
    fn width(&self) -> usize {
        match self {
            Self::Keyed(key, _) => key.width(),
            _ => 1,
        }
    }

    // The first of each pair is the position.
    fn is_power_of_two(&self) -> bool {
        match self {
            Self::Group(rows) => rows.iter().enumerate().any(|(at, _)| at.is_power_of_two()),
            _ => false,
        }
    }

    fn count(&self) -> usize {
        match self {
            Self::Group(rows) => rows.iter().count(),
            _ => 1,
        }
    }
}

impl Walker {
    // The filter is another type with a method of the same name.
    fn visible(&self, row: &Row) -> bool {
        match row {
            Row::Keyed(_, row) => self.filter.visible(row),
            _ => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Row;

    // An enum of this name outside the tests holds no other.
    enum Step {
        Leaf,
        Keyed(Box<Step>),
        Group(Vec<Step>),
    }

    fn leaves(step: &Step) -> usize {
        match step {
            Step::Group(steps) => steps.iter().map(leaves).sum(),
            _ => 1,
        }
    }

    fn keys(row: &Row) -> usize {
        match row {
            Row::Keyed(_, row) => 1 + keys(row),
            _ => 0,
        }
    }
}
