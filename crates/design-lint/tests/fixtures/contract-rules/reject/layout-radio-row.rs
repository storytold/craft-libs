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
