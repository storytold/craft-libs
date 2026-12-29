//! Rows with radio buttons that `layout/radio-row` accepts.

fn wrapped(ui: &mut Ui) {
    Row::new().gap(Gap::Item).wrap(true).show(ui, |ui, _| {
        Radio::new(1u8).label("Relative").show(ui);
        Radio::new(2u8).label("Absolute").show(ui);
    });
    Row::new().wrap(narrow).show(ui, |ui, _| {
        for (value, name) in NAMES {
            Radio::new(value).label(name).show(ui);
        }
    });
}

/// One radio button beside the control it turns on.
fn beside(ui: &mut Ui) {
    Row::new().show(ui, |ui, _| {
        Radio::new(1u8).label("Fixed size").show(ui);
        width.show(ui);
    });
}

/// One of two radio buttons, by a branch.
fn branched(ui: &mut Ui) {
    Row::new().show(ui, |ui, _| {
        if on {
            Radio::new(1u8).show(ui)
        } else {
            Radio::new(2u8).show(ui)
        };
    });
    Row::new().show(ui, |ui, _| {
        match unit {
            Some(_) => Radio::new(1u8).show(ui),
            None => Radio::new(2u8).show(ui),
        };
    });
    Row::new().show(ui, |ui, _| {
        match unit {
            Some(_) if picked(Radio::new(1u8).show(ui)) => other.show(ui),
            None => Radio::new(2u8).show(ui),
            _ => other.show(ui),
        };
    });
}

/// The stack inside lays the radio buttons out.
fn nested(ui: &mut Ui) {
    Row::new().show(ui, |ui, _| {
        Stack::new().show(ui, |ui, _| {
            Radio::new(1u8).label("Relative").show(ui);
            Radio::new(2u8).label("Absolute").show(ui);
        });
    });
    Stack::new().show(ui, |ui, _| {
        Radio::new(1u8).label("Relative").show(ui);
        Radio::new(2u8).label("Absolute").show(ui);
    });
}

/// The function declared in the row shows its radio button in the stack.
fn declared_inside(ui: &mut Ui) {
    Row::new().show(ui, |ui, _| {
        fn stacked(ui: &mut Ui) {
            Radio::new(2u8).show(ui);
        }
        Radio::new(1u8).show(ui);
        Stack::new().show(ui, |ui, _| stacked(ui));
    });
}

fn positioned(ui: &mut Ui) {
    Row::new().show(ui, |ui, _| {
        Stack::new().show_at(ui, rect, |ui, _| {
            Radio::new(1u8).show(ui);
            Radio::new(2u8).show(ui);
        });
    });
}
