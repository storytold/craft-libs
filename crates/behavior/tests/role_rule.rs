//! The fields each AccessKit role requires (`role_violations`).

use accesskit::Role;
use craft_behavior::{RoleRule, role_violations};

#[test]
fn a_heading_needs_a_name_and_a_level() {
    let heading = RoleRule::new(Role::Heading);
    assert_eq!(role_violations(&heading), ["a name", "a level"]);
    assert_eq!(role_violations(&heading.clone().leveled(true)), ["a name"]);
    assert_eq!(role_violations(&heading.clone().named(true)), ["a level"]);
    assert_eq!(role_violations(&heading.named(true).leveled(true)), [""; 0]);
    assert_eq!(role_violations(&RoleRule::new(Role::Paragraph)), [""; 0], "a paragraph is read by its text");
}
