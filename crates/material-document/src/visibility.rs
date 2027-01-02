//! Visibility conditions of exposed graph inputs.
//!
//! A condition is a small expression over the graph's input values, for example
//! `input["mode"] == 1 && !input.invert`. It reads inputs as `input.name` or `input["name"]`
//! and supports numbers, `true`, `false`, `!`, `&&`, `||`, comparisons, `+ - * /` and
//! parentheses. A value is true when it is not zero.
//!
//! Conditions this reader cannot evaluate (unknown syntax, missing inputs or non-finite arithmetic) count as
//! visible, so an input is never hidden by mistake.

mod visibility_parser;

use visibility_parser::VisibilityParser;

/// Whether an input with condition `condition` is shown. `value` returns the current value of
/// an input by identifier, as a number.
pub fn visible(condition: &str, value: impl Fn(&str) -> Option<f64>) -> bool {
    evaluate(condition, value).unwrap_or(true)
}

/// Evaluate a visibility condition, returning no result when its syntax or input values cannot be resolved.
pub fn evaluate(condition: &str, value: impl Fn(&str) -> Option<f64>) -> Option<bool> {
    VisibilityParser::evaluate(condition, value)
}

#[cfg(test)]
mod tests {
    use super::visible;

    fn inputs(name: &str) -> Option<f64> {
        match name {
            "mode" => Some(1.0),
            "count" => Some(3.0),
            "invert" => Some(0.0),
            _ => None,
        }
    }

    #[test]
    fn conditions_follow_the_input_values() {
        for (condition, shown) in [
            ("", true),
            ("input[\"mode\"] == 1", true),
            ("input.mode == 0", false),
            ("!input.invert", true),
            ("input.count > 2 && input.mode != 1", false),
            ("input.count >= 4 || input['mode'] == 1", true),
            ("(input.count * input.mode) >= 3", true),
            ("!(input.mode == 1 && input.count > 1)", false),
            ("false", false),
            ("input.invert", false),
        ] {
            assert_eq!(visible(condition, inputs), shown, "{condition}");
        }
    }

    #[test]
    fn undefined_ratios_keep_the_input_visible_before_comparison() {
        let condition = "input.mode / input.invert < 0";

        assert!(visible(condition, inputs));
        assert!(visible("input.invert / input.invert == 1", inputs));
        assert!(visible("1 / (1 / input.invert) > 0", inputs));
        assert!(!visible("input.mode / input.count < 0", inputs));
    }

    #[test]
    fn negation_applies_to_its_operand_before_comparison() {
        assert!(!visible("!input.count == 1", inputs));
        assert!(visible("!input.invert + 1", inputs));
        assert!(visible("!(input.count == 1)", inputs));
    }

    #[test]
    fn unreadable_conditions_keep_the_input_visible() {
        let deep = "(".repeat(200);
        for condition in ["input.missing == 1", "input[\"mode\" == 1", "mode ==", "input.mode == 1 )", deep.as_str()] {
            assert!(visible(condition, inputs), "{condition}");
        }
    }
}
