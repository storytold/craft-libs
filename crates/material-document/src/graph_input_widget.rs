use serde::{Deserialize, Serialize};

use crate::{ExposedParameter, ParameterEditor, Value, ValueType};

/// The editor declared for an input type, with its ordered SBS options.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphInputWidget {
    pub value_type: ValueType,
    pub name: String,
    pub options: Vec<(String, String)>,
}

impl GraphInputWidget {
    pub fn editors(value_type: ValueType) -> &'static [(&'static str, &'static str)] {
        match value_type {
            ValueType::Float => &[("slider", "Slider"), ("angle", "Angle"), ("color", "Grayscale"), ("functionbutton", "Function")],
            ValueType::Boolean => &[("buttons", "Toggle"), ("enumbuttons", "Button group"), ("functionbutton", "Function")],
            ValueType::String => &[("text", "Text"), ("functionbutton", "Function")],
            ValueType::Float2 => {
                &[("slider", "Slider"), ("position", "Position"), ("reverseposition", "Transform offset"), ("functionbutton", "Function")]
            }
            ValueType::Float3 => &[("slider", "Slider"), ("color", "RGB color"), ("functionbutton", "Function")],
            ValueType::Float4 => &[
                ("slider", "Slider"),
                ("transformation", "Inverse transform"),
                ("straighttransform", "Forward transform"),
                ("color", "RGBA color"),
                ("functionbutton", "Function"),
            ],
            ValueType::Integer => {
                &[("slider", "Slider"), ("enumbuttons", "Button group"), ("dropdownlist", "Drop down list"), ("functionbutton", "Function")]
            }
            ValueType::Integer2 => &[("slider", "Slider"), ("sizepow2", "Power-of-two size"), ("functionbutton", "Function")],
            ValueType::Integer3 | ValueType::Integer4 => &[("slider", "Slider"), ("functionbutton", "Function")],
        }
    }

    pub fn for_type(value_type: ValueType) -> Self {
        let name = match value_type {
            ValueType::Boolean => "buttons",
            ValueType::String => "text",
            _ => "slider",
        };
        Self { value_type, name: name.into(), options: Vec::new() }
    }

    /// Construct a new editor declaration and its reset value when the author changes editors.
    pub fn select(&mut self, name: String) -> Value {
        self.options.clear();
        self.name = name;
        let mut initial = self.value_type.default_value();
        if self.value_type == ValueType::Float && self.name != "angle" {
            initial = Value::Float(1.0);
        }
        match self.name.as_str() {
            "angle" => self.set_option("valueInterpretation", "angle".into()),
            "functionbutton" => self.set_option("valueInterpretation", "functor".into()),
            "color" => {
                self.set_option("valueInterpretation", "color".into());
                self.set_option("clamp", "1".into());
            }
            "transformation" | "straighttransform" => {
                initial = Value::Float4([1.0, 0.0, 0.0, 1.0]);
                self.set_option("valueInterpretation", "matrix".into());
            }
            "buttons" | "enumbuttons" if self.value_type == ValueType::Boolean => {
                self.set_option("label0", "False".into());
                self.set_option("label1", "True".into());
            }
            "dropdownlist" | "enumbuttons" => self.set_option("parameters", "0;0;0".into()),
            _ => {}
        }
        if matches!(self.name.as_str(), "slider" | "angle" | "color" | "sizepow2") {
            let integer = matches!(self.value_type, ValueType::Integer | ValueType::Integer2 | ValueType::Integer3 | ValueType::Integer4);
            self.set_option("min", "0".into());
            self.set_option("max", if self.name == "sizepow2" { "12" } else { "1" }.into());
            if self.name != "color" {
                self.set_option("clamp", "0".into());
            }
            if self.name == "slider" {
                self.set_option("step", if integer { "1" } else { "0.01" }.into());
            }
        }
        self.set_option("default", String::new());
        initial
    }

    pub fn set_option(&mut self, name: &str, value: String) {
        if let Some((_, existing)) = self.options.iter_mut().find(|(key, _)| key == name) {
            *existing = value;
        } else {
            self.options.push((name.into(), value));
        }
    }

    /// Enforce an authored clamp on the stored scalar or on each vector component.
    pub fn clamp_default(&self, value: &mut Value) {
        if ValueType::of(value) != Some(self.value_type) || matches!(self.name.as_str(), "dropdownlist" | "enumbuttons") {
            return;
        }

        let mut input = ExposedParameter::new("", value.clone());
        self.configure(&mut input);
        input.clamp_value(value);
    }

    pub fn interprets_color(&self) -> bool {
        self.name == "color" || self.options.iter().any(|(name, value)| name == "valueInterpretation" && value == "color")
    }

    /// Interpret the declared control without changing the value type carried by a wire.
    pub fn parameter(&self, id: &str, value: &Value) -> Option<ExposedParameter> {
        if ValueType::of(value) != Some(self.value_type) {
            return None;
        }

        let mut input = ExposedParameter::new(id, value.clone());
        self.configure(&mut input);
        input.widget = Some(Box::new(self.clone()));
        Some(input)
    }

    /// Old declarations may have their endpoints reversed, including an implicit endpoint.
    pub fn normalize_range(&mut self) {
        let (min, max) = self.range();
        if min > max {
            self.set_option("min", max.to_string());
            self.set_option("max", min.to_string());
        }
    }

    pub fn range(&self) -> (f32, f32) {
        let mut bounds = (0.0, 1.0);
        for (key, raw) in &self.options {
            match key.as_str() {
                "min" => bounds.0 = numeric_option(raw).unwrap_or(bounds.0),
                "max" => bounds.1 = numeric_option(raw).unwrap_or(bounds.1),
                _ => {}
            }
        }
        bounds
    }

    /// Copy the widget's range, clamp, step and list of choices to `input`, and select the editor that the widget names.
    ///
    /// An option that the widget does not have leaves that setting of `input` unchanged, and so does a minimum or maximum
    /// that is not a number. A list becomes empty when the value of a complete pair of value and label is not an integer,
    /// and a last value without a label is ignored.
    ///
    /// The stored editor is cleared when `input` cannot use the widget's editor, or when that editor is both the first
    /// choice of `input` and the usual one of its value type. The dropdown of an integer list is therefore stored. A
    /// widget with an unknown name leaves the stored editor unchanged.
    pub fn configure(&self, input: &mut ExposedParameter) {
        for (name, text) in &self.options {
            match name.as_str() {
                "min" => input.min = numeric_option(text).unwrap_or(input.min),
                "max" => input.max = numeric_option(text).unwrap_or(input.max),
                "clamp" => input.clamp = numeric_option(text).is_some_and(|v| v != 0.0),
                "step" => input.step = numeric_option(text).filter(|step| *step > 0.0),
                "parameters" if matches!(self.name.as_str(), "dropdownlist" | "enumbuttons") => {
                    let mut parts = text.split(';').skip(1);
                    let mut values = Vec::new();
                    let mut labels = Vec::new();
                    while let (Some(value), Some(label)) = (parts.next(), parts.next()) {
                        let Ok(value) = value.parse::<i32>() else {
                            values.clear();
                            labels.clear();
                            break;
                        };

                        values.push(value);
                        labels.push(label.to_owned());
                    }
                    input.option_values = values;
                    input.options = labels;
                }
                _ => {}
            }
        }
        let editor = match self.name.as_str() {
            "slider" if self.interprets_color() && matches!(input.default, Value::Color(_) | Value::Float3(_) | Value::Float4(_)) => {
                ParameterEditor::Color
            }
            "slider" => ParameterEditor::Slider,
            "angle" => ParameterEditor::Angle,
            "functionbutton" => ParameterEditor::Function,
            "inputfield" => ParameterEditor::Input,
            "color" => ParameterEditor::Color,
            "dropdownlist" | "enumbuttons" if matches!(input.default, Value::Int(_)) => ParameterEditor::Dropdown,
            "buttons" => ParameterEditor::Toggle,
            "text" => ParameterEditor::Text,
            _ => return,
        };

        // An integer list opens as a dropdown, so there even the value type's usual editor has to be stored
        let choices = input.editor_choices();
        let implied = choices.first() == Some(&editor) && ParameterEditor::for_value(&input.default) == editor;
        input.editor = (choices.contains(&editor) && !implied).then_some(editor);
    }
}

fn numeric_option(raw: &str) -> Option<f32> {
    raw.trim_start().split(|ch: char| ch == ';' || ch.is_whitespace()).next()?.parse::<f32>().ok().filter(|v| v.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slider_selected_for_an_integer_list_stays_a_slider() {
        let mut widget = GraphInputWidget::for_type(ValueType::Integer);
        let mut input = ExposedParameter::new("mode", Value::Int(0));
        widget.configure(&mut input);
        assert_eq!(input.editor, None);

        widget.select("dropdownlist".into());
        widget.set_option("parameters", "0;3;Low;7;High".into());
        widget.configure(&mut input);
        assert_eq!(input.option_values, [3, 7]);
        assert_eq!(input.editor(), ParameterEditor::Dropdown);

        widget.select("slider".into());
        widget.configure(&mut input);
        assert!(input.has_integer_list());
        assert_eq!(input.editor(), ParameterEditor::Slider);
    }
}
