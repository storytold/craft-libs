//! #14415: Channel Mixer controls through public widgets and real pointer/key events.
use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::Mixed;
use craft_imaging::ui::adjust::{AdjustContext, ChannelMixer, ChannelMixerEditor, HostedAdjustDialog, SelectiveColor, SelectiveColorEditor};
use craft_ui::contract::{Bind, Role};
use craft_ui::dialog::DialogHost;
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Key, Modifiers, vec2};

fn editor(start: ChannelMixer) -> (Fixture, Rc<RefCell<ChannelMixer>>) {
    let value = Rc::new(RefCell::new(start));
    let held = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        let _ = ChannelMixerEditor::new("Channel Mixer", Bind::bound(&mut *held.borrow_mut())).show(ui);
    });
    fixture.room(vec2(640.0, 800.0));
    fixture.settle();
    (fixture, value)
}

fn target(fixture: &Fixture, role: Role, label: &str) -> Target {
    fixture
        .by_role(role)
        .into_iter()
        .find(|target| fixture.tree().name_of(target.node) == Some(label))
        .unwrap_or_else(|| panic!("the {role:?} named {label}"))
}

fn outputs(fixture: &Fixture) -> Vec<(String, bool)> {
    let tree = fixture.tree();
    fixture
        .by_role(Role::RADIO_BUTTON)
        .iter()
        .map(|target| (tree.name_of(target.node).unwrap_or_default().to_owned(), tree.toggled_of(target.node) == Some(Mixed::Same(true))))
        .collect()
}

/// The channel name must be painted beside its own swatch, above the similarly named source sliders.
fn assert_output_captions(fixture: &Fixture, names: &[&str]) {
    for (index, &name) in names.iter().enumerate() {
        let swatch = target(fixture, Role::RADIO_BUTTON, name).rect;
        let next = names.get(index + 1).map(|next| target(fixture, Role::RADIO_BUTTON, next).rect.left());
        assert!(
            fixture.texts().iter().any(|paint| {
                paint.text == name
                    && paint.rect.left() >= swatch.right()
                    && next.is_none_or(|edge| paint.rect.right() <= edge)
                    && swatch.y_range().contains(paint.rect.center().y)
            }),
            "missing visible caption beside the {name} swatch"
        );
    }
}

fn type_into(fixture: &mut Fixture, label: &str, text: &str) {
    let field = target(fixture, Role::SPIN_BUTTON, label);
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text(text).key(Key::Tab, Modifiers::NONE).settle();
}

#[trial]
fn channel_mixer_outputs_are_named_swatches_with_red_selected_initially() {
    let (mut fixture, value) = editor(ChannelMixer::default());
    assert!(fixture.by_role(Role::COMBO_BOX).is_empty());
    assert_eq!(outputs(&fixture), vec![("Red".into(), true), ("Green".into(), false), ("Blue".into(), false)]);
    assert_output_captions(&fixture, &["Red", "Green", "Blue"]);
    let green = target(&fixture, Role::RADIO_BUTTON, "Green");
    fixture.click(&green).settle();
    assert_eq!(outputs(&fixture), vec![("Red".into(), false), ("Green".into(), true), ("Blue".into(), false)]);
    assert_eq!(*value.borrow(), ChannelMixer::default(), "choosing an output is view state");
    type_into(&mut fixture, "Red", "37");
    assert_eq!(value.borrow().green, [37.0, 100.0, 0.0, 0.0]);
    assert_eq!(value.borrow().red, ChannelMixer::default().red);
    assert_eq!(value.borrow().blue, ChannelMixer::default().blue);
}

#[trial]
fn channel_mixer_monochrome_precedes_sources_and_has_one_gray_output() {
    let (mut fixture, value) = editor(ChannelMixer::default());
    let mono = target(&fixture, Role::CHECK_BOX, "Monochrome");
    let red = target(&fixture, Role::SPIN_BUTTON, "Red");
    let output = target(&fixture, Role::RADIO_BUTTON, "Red");
    assert!(output.rect.bottom() <= mono.rect.top());
    assert!(mono.rect.bottom() <= red.rect.top());
    fixture.click(&mono).settle();
    assert_eq!(outputs(&fixture), vec![("Gray".into(), true)]);
    assert_output_captions(&fixture, &["Gray"]);
    assert_eq!(value.borrow().gray, Some(ChannelMixer::MONOCHROME_START));
    type_into(&mut fixture, "Blue", "27");
    assert_eq!(value.borrow().gray, Some([40.0, 40.0, 27.0, 0.0]));
    assert_eq!(value.borrow().red, ChannelMixer::default().red, "no RGB matrix change");
}

#[trial]
fn channel_mixer_source_and_constant_fields_use_plain_integers() {
    // A preset can supply fractions: formatting the idle fields must not change the model.
    let start = ChannelMixer::new([-25.4, 26.4, 0.0, -13.4], [0.0, 100.0, 0.0, 0.0], [0.0, 0.0, 100.0, 0.0], None);
    let (mut fixture, value) = editor(start);
    for (label, text) in [("Red", "-25"), ("Green", "26"), ("Blue", "0"), ("Constant", "-13")] {
        let field = target(&fixture, Role::SPIN_BUTTON, label);
        assert_eq!(fixture.tree().value_of(field.node), Some(text), "{label}");
    }
    assert_eq!(*value.borrow(), start, "display rounding does not edit the imported mix");
    type_into(&mut fixture, "Constant", "-37");
    assert_eq!(value.borrow().red, [-25.0, 26.0, 0.0, -37.0]);
}

#[trial]
fn channel_mixer_slider_release_selects_its_number_for_typing() {
    for (label, index, drag) in [("Red", 0, false), ("Constant", 3, true)] {
        let (mut fixture, value) = editor(ChannelMixer::default());
        let slider = target(&fixture, Role::SLIDER, label);
        if drag {
            fixture.drag_at(slider.rect.center(), vec2(slider.rect.width() * 0.2, 0.0)).settle();
        } else {
            fixture.click(&slider).settle();
        }
        let number = target(&fixture, Role::SPIN_BUTTON, label);
        assert_eq!(fixture.tree().focused_key(), number.node, "{label} number takes focus on slider release");
        fixture.type_text("17").key(Key::Tab, Modifiers::NONE).settle();
        assert_eq!(value.borrow().red[index], 17.0, "{label} typing replaces the selected number");
    }
}

#[trial]
fn channel_mixer_total_warns_with_an_icon_only_above_100() {
    for (red, green, text, warns) in [
        (0.0, 0.0, "0 %", false),
        (100.0, 0.0, "100 %", false),
        (100.0, 1.0, "101 %", true),
        (180.0, 0.0, "180 %", true),
        (200.0, 180.0, "380 %", true),
    ] {
        let start = ChannelMixer::new([red, green, 0.0, 0.0], [0.0; 4], [0.0; 4], None);
        let (fixture, _) = editor(start);
        let total = fixture.texts().iter().find(|paint| paint.text == text).expect("unsigned total is painted");
        let warning = fixture
            .by_role(Role::IMAGE)
            .into_iter()
            .find(|target| fixture.tree().name_of(target.node).is_some_and(|label| label.contains("over 100 percent")));
        assert_eq!(warning.is_some(), warns, "{text}");
        if let Some(warning) = warning {
            assert!(warning.rect.right() <= total.rect.left(), "warning precedes the value");
        }
    }
}

#[trial]
fn channel_mixer_negative_total_retains_the_existing_display() {
    let start = ChannelMixer::new([-20.0, -20.0, -20.0, 0.0], [0.0; 4], [0.0; 4], None);
    let (fixture, _) = editor(start);
    assert!(fixture.texts().iter().any(|paint| paint.text == "-60%"));
    assert!(fixture.by_role(Role::IMAGE).is_empty());
}

#[trial]
fn channel_mixer_first_editable_field_is_red_and_opening_selects_its_text() {
    type Dialog = HostedAdjustDialog<ChannelMixer>;
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = host.clone();
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(vec2(1000.0, 900.0));
    host.borrow_mut().open(Dialog::new("channel-mixer-layout", "Channel Mixer", ChannelMixer::default(), |ui, value, cx| {
        let _ = ChannelMixerEditor::new("Channel Mixer", Bind::bound(value)).context(cx.context).show(ui);
        None
    }));
    fixture.settle();
    assert_eq!(fixture.tree().name_of(fixture.tree().focused_key()), Some("Red"));
    fixture.type_text("17").key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(host.borrow().get::<Dialog>().unwrap().value().red[0], 17.0, "typing replaces the selected opening value");
}

#[trial]
fn channel_mixer_layout_does_not_replace_selective_colors_dropdown() {
    let mut value = SelectiveColor::default();
    let mut fixture = Fixture::new(move |ui| {
        let _ = SelectiveColorEditor::new("Selective Color", Bind::bound(&mut value)).show(ui);
    });
    fixture.settle();
    let select = target(&fixture, Role::COMBO_BOX, "Colors");
    assert_eq!(fixture.tree().value_of(select.node), Some("Reds"));
    let cyan = target(&fixture, Role::SPIN_BUTTON, "Cyan");
    assert!(fixture.tree().value_of(cyan.node).is_some_and(|text| text.ends_with('%')));
    assert_eq!(fixture.tree().numeric_of(cyan.node).unwrap().value, Some(0.0));
}

#[trial]
fn channel_mixer_properties_keeps_its_existing_select_units_and_order() {
    let mut value = ChannelMixer::default();
    let mut fixture = Fixture::new(move |ui| {
        let _ = ChannelMixerEditor::new("Channel Mixer", Bind::bound(&mut value)).context(AdjustContext::properties(true)).show(ui);
    });
    fixture.room(vec2(640.0, 800.0));
    fixture.settle();
    assert!(outputs(&fixture).is_empty());
    assert_eq!(fixture.tree().value_of(target(&fixture, Role::COMBO_BOX, "Output Channel").node), Some("Red"));
    let red = target(&fixture, Role::SPIN_BUTTON, "Red");
    assert!(fixture.tree().value_of(red.node).is_some_and(|text| text.ends_with('%')));
    assert_eq!(fixture.tree().numeric_of(red.node).unwrap().value, Some(100.0));
    assert!(fixture.texts().iter().any(|paint| paint.text == "+100%"));
    let mono = target(&fixture, Role::CHECK_BOX, "Monochrome");
    let constant = target(&fixture, Role::SPIN_BUTTON, "Constant");
    assert!(mono.rect.top() >= constant.rect.bottom());
}
