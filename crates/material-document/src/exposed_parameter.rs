use serde::{Deserialize, Serialize};

use crate::{ParameterEditor, Value};

/// The kind of value an exposed graph input carries
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExposedParameter {
    /// Identifier, unique in the graph
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub group: String,
    pub default: Value,
    /// A standalone SBS function can explicitly declare a wireable argument.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub connectable: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub user_data: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub editor: Option<ParameterEditor>,
    #[serde(default)]
    pub clamp: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<f32>,
    #[serde(default)]
    pub min: f32,
    #[serde(default = "one")]
    pub max: f32,
    /// Labels for an enum or an integer list
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    /// The stored value of each option when the values are not 0, 1, 2, …; empty otherwise
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub option_values: Vec<i32>,
    /// When the input is shown, as a condition over the graph's inputs (see [`crate::visibility`])
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub visible_if: String,
    /// Native editor-specific options, including component names and alternate presentations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub widget: Option<Box<crate::GraphInputWidget>>,
}

fn one() -> f32 {
    1.0
}

impl ExposedParameter {
    pub fn new(id: &str, default: Value) -> Self {
        Self {
            id: id.into(),
            label: id.into(),
            default,
            connectable: false,
            group: String::new(),
            description: String::new(),
            user_data: String::new(),
            editor: None,
            clamp: false,
            step: None,
            min: 0.0,
            max: 1.0,
            options: Vec::new(),
            option_values: Vec::new(),
            visible_if: String::new(),
            widget: None,
        }
    }

    /// Apply the input author's limits to each numeric component.
    pub fn clamp_value(&self, value: &mut Value) {
        if !self.clamp || self.editor() == ParameterEditor::Dropdown {
            return;
        }

        let (low, high) = (self.min.min(self.max), self.max.max(self.min));
        let floats = |xs: &mut [f32]| xs.iter_mut().for_each(|v| *v = v.clamp(low, high));
        let min = low.ceil() as i32;
        let max = (high.floor() as i32).max(min);
        let ints = |xs: &mut [i32]| xs.iter_mut().for_each(|v| *v = (*v).clamp(min, max));
        match value {
            Value::Float(x) => floats(std::slice::from_mut(x)),
            Value::Float2(xs) => floats(xs),
            Value::Float3(xs) => floats(xs),
            Value::Float4(xs) | Value::Color(xs) => floats(xs),
            Value::Int(x) => ints(std::slice::from_mut(x)),
            Value::Int2(xs) => ints(xs),
            Value::Int3(xs) => ints(xs),
            Value::Int4(xs) => ints(xs),
            _ => {}
        }
    }

    pub fn clamp_default(&mut self) {
        if self.clamp {
            let mut value = self.default.clone();
            self.clamp_value(&mut value);
            self.default = value;
        }
    }

    /// Whether the input is an integer chosen from labeled options, whose values are 0, 1, 2, … unless they are stored.
    pub fn has_integer_list(&self) -> bool {
        matches!(self.default, Value::Int(_))
            && !self.options.is_empty()
            && (self.option_values.is_empty() || self.option_values.len() == self.options.len())
    }

    /// The editors that this input can use, with the usual one first. For an integer list that is the dropdown.
    pub fn editor_choices(&self) -> &'static [ParameterEditor] {
        if self.has_integer_list() {
            &[ParameterEditor::Dropdown, ParameterEditor::Slider, ParameterEditor::Input, ParameterEditor::Function]
        } else {
            ParameterEditor::choices(&self.default)
        }
    }

    /// The editor to show: the stored one if this input can use it, and otherwise the first of
    /// [`editor_choices`](Self::editor_choices). An input without choices, such as a curve, gets
    /// [`ParameterEditor::Input`].
    pub fn editor(&self) -> ParameterEditor {
        let choices = self.editor_choices();
        self.editor.filter(|editor| choices.contains(editor)).or_else(|| choices.first().copied()).unwrap_or(ParameterEditor::Input)
    }

    pub fn step(&self) -> f32 {
        self.step.filter(|step| step.is_finite() && *step > 0.0).unwrap_or(match self.default {
            Value::Int(_) | Value::Int2(_) | Value::Int3(_) | Value::Int4(_) | Value::Enum(_) => 1.0,
            _ => 0.01,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_integer_list_with_sequential_values_is_a_dropdown() {
        let mut input = ExposedParameter::new("mode", Value::Int(2));
        input.clamp = true;
        assert!(!input.has_integer_list());
        input.options = ["Low", "Medium", "High"].map(String::from).to_vec();
        assert_eq!(input.editor(), ParameterEditor::Dropdown);
        input.clamp_default();
        assert_eq!(input.default, Value::Int(2));

        // Every editor of an integer without a list stays selectable
        for editor in ParameterEditor::choices(&input.default) {
            input.editor = Some(*editor);
            assert_eq!(input.editor(), *editor);
        }

        input.editor = None;
        input.option_values = vec![0, 1];
        assert_eq!(input.editor(), ParameterEditor::Slider);
    }
}
