// Functions that call themselves on a variant that holds the enum and take another such variant by the wildcard arm.

enum Row {
    Separator,
    Item(u32),
    Keyed(String, Box<Row>),
    Hidden(Option<Box<Self>>),
    Submenu { label: String, rows: Vec<Row> },
}

fn offered(row: &Row) -> bool {
    match row {
        Row::Item(_) => false,
        Row::Submenu { rows, .. } => rows.iter().all(offered),
        _ => true, // reported
    }
}

fn items(row: &Row) -> usize {
    match *row {
        Row::Item(_) => 1,
        Row::Submenu { ref rows, .. } => {
            let counts = rows.iter().map(|row| items(row));
            counts.sum()
        }
        Row::Keyed(_, ref row) => self::items(row),
        ref other if other.is_separator() => 0,
        ref _other => 0, // reported
    }
}

impl Row {
    fn is_separator(&self) -> bool {
        match self {
            Self::Separator => true,
            Self::Keyed(_, row) => row.is_separator(),
            _ => false, // reported
        }
    }

    fn depth(row: &Self) -> usize {
        match row {
            Row::Keyed(_, row) | Row::Hidden(Some(row)) => vec![Self::depth(row)].len(),
            _ => 0, // reported
        }
    }

    fn in_a_closure(&self) -> bool {
        match self {
            Self::Submenu { rows: inner, .. } => inner.as_slice().iter().enumerate().any(|(_, row)| row.in_a_closure()),
            _ => false, // reported
        }
    }

    fn in_a_loop(&self) -> bool {
        match self {
            Self::Submenu { rows, .. } => {
                for row in rows {
                    if row.in_a_loop() {
                        return true;
                    }
                }
                false
            }
            _ => false, // reported
        }
    }

    fn in_an_option(&self) -> bool {
        match self {
            Self::Hidden(row) => row.as_ref().is_some_and(|row| row.in_an_option()),
            _ => false, // reported
        }
    }

    fn of_the_first(&self) -> bool {
        match self {
            Self::Submenu { rows, .. } => rows[0].of_the_first(),
            _ => false, // reported
        }
    }
}

trait Labelled {
    fn label(&self, row: &Row) -> String {
        match row {
            Row::Keyed(_, row) => self.label(row),
            Row::Submenu { label, .. } => label.clone(),
            _ => String::new(), // reported
        }
    }
}

fn outer(row: &Row) -> bool {
    fn inner(row: &Row) -> bool {
        match row {
            Row::Keyed(_, row) => inner(row),
            _ => false, // reported
        }
    }
    inner(row)
}
