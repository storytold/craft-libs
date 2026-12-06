//! A Help menu offers one reporting route and retains the configured tracker for browser fallback.

use craft_menu::{HelpCommand, HelpLabels, HelpMenu, Node};
use craft_ui::testing::trial;

#[trial]
fn bug_reporting_uses_one_menu_slot_and_keeps_the_apps_issue_tracker() {
    let labels = HelpLabels::default();
    let report_command = |help: &HelpMenu| {
        help.items(&labels)
            .into_iter()
            .filter_map(|node| match node {
                Node::Item(item) => HelpCommand::from_command(&item.command),
                _ => None,
            })
            .filter(|command| matches!(command, HelpCommand::ReportIssue | HelpCommand::ReportBug))
            .collect::<Vec<_>>()
    };
    let help = HelpMenu::new("Test App");
    assert!(report_command(&help).is_empty(), "reporting needs app configuration");

    let help = help.report_issue_repo("example-org/example-app");
    let browser_command = HelpCommand::ReportIssue.command_id().into();
    let issue_url = "https://github.com/example-org/example-app/issues";
    assert_eq!(report_command(&help), [HelpCommand::ReportIssue]);
    assert_eq!(help.url(&browser_command), Some(issue_url));

    let help = help.report_bug(true);
    assert_eq!(report_command(&help), [HelpCommand::ReportBug], "the in-app dialog replaces the browser row");
    assert_eq!(help.issue_report_url(), Some(issue_url), "the app can still offer the browser destination");
    assert!(help.url(&HelpCommand::ReportBug.command_id().into()).is_none(), "the in-app command opens the dialog");

    let custom_url = "https://issues.example.org/new";
    let help = help.report_bug(false).report_issue(custom_url);
    assert_eq!(report_command(&help), [HelpCommand::ReportIssue]);
    assert_eq!(help.url(&browser_command), Some(custom_url), "existing custom tracker URLs still work");
}
