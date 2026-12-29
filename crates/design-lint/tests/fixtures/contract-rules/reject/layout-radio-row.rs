//! Rows that hold two or more radio buttons and do not wrap.

fn two(ui: &mut Ui) {
    Row::new().show(ui, |ui, _| {
        Radio::new(1u8).label("Relative").show(ui);
        Radio::new(2u8).label("Absolute").show(ui);
    });
}

fn looped(ui: &mut Ui) {
    crate::layout_components::Row::new().wrap(true).gap(Gap::Item).wrap(false).show(ui, |ui, _| {
        for (value, name) in NAMES {
            Radio::new(value).label(name).show(ui);
        }
    });
}

fn labelled(ui: &mut Ui) {
    RadioGroup::new("Orientation", value).show(ui, |ui, cx| {
        Row::new().show(ui, |ui, _| {
            cx.labelled(ui, "portrait", "Portrait", side, Radio::new(1u8));
            if wide {
                cx.labelled(ui, "landscape", "Landscape", side, Radio::new(2u8));
            }
        });
    });
}

fn positioned(ui: &mut Ui) {
    Row::new().show_at(ui, rect, |ui, _| {
        Radio::new(1u8).show(ui);
        Radio::new(2u8).show(ui);
    });
}

fn listed(ui: &mut Ui) {
    Row::new().show(ui, |ui, _| {
        for radio in [Radio::new(1u8), Radio::new(2u8)] {
            radio.show(ui);
        }
    });
}

fn listed_in_a_condition(ui: &mut Ui) {
    Row::new().show(ui, |ui, _| {
        while let Some(radio) = next_of([Radio::new(1u8), Radio::new(2u8)]) {
            radio.show(ui);
        }
    });
}

fn shown_by_a_guard(ui: &mut Ui) {
    Row::new().show(ui, |ui, _| {
        match unit {
            _ if picked(Radio::new(1u8).show(ui)) => Radio::new(2u8).show(ui),
            _ => other.show(ui),
        };
    });
}

/// The guard shows its radio button also when it refuses its arm.
fn shown_by_a_guard_that_refuses(ui: &mut Ui) {
    Row::new().show(ui, |ui, _| {
        match unit {
            _ if picked(Radio::new(1u8).show(ui)) => other.show(ui),
            _ => Radio::new(2u8).show(ui),
        };
    });
}

/// A row in a function that another row's body declares is checked too.
fn declared_inside(ui: &mut Ui) {
    Row::new().show(ui, |ui, _| {
        fn row(ui: &mut Ui) {
            Row::new().show(ui, |ui, _| {
                Radio::new(1u8).show(ui);
                Radio::new(2u8).show(ui);
            });
        }
        Stack::new().show(ui, |ui, _| row(ui));
    });
}
