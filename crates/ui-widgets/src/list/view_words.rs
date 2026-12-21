//! Built-in words of `FindingsList`, `EventList` and `UndoList`.

use crate::runtime::env::WordTemplate;

craft_ui::words! {
    /// The words of the findings summary.
    pub struct FindingsWords {
        no_errors: "findings.noErrors" = "No errors";
        info: "findings.info" = "Info";
        warning: "findings.warning" = "Warning";
        error: "findings.error" = "Error";
        counts: template "findings.counts" = "{errors}, {warnings}";
        errors: count "findings.errors" = "{n} error" | "{n} errors";
        warnings: count "findings.warnings" = "{n} warning" | "{n} warnings";
    }
}

craft_ui::words! {
    /// The words of the event list: level names, row text and the count beside each level.
    pub struct EventWords {
        info: "eventLog.info" = "Info";
        success: "eventLog.success" = "Success";
        warning: "eventLog.warning" = "Warning";
        error: "eventLog.error" = "Error";
        /// An event that happened several times in a row: `{message}`, `{count}`.
        repeated: template "eventLog.repeated" = "{message}  (\u{d7}{count})";
        /// A row's accessible name, which starts with the message the row shows: `{message}`, `{level}` and `{age}`.
        row_name: template "eventLog.rowName" = "{message}, {level}, {age}";
        /// A console row's accessible name, which starts with the message the row shows: `{message}` and `{level}`.
        console_row_name: template "eventLog.consoleRowName" = "{message}, {level}";
        /// The details line over the selected event's message: `{level}`, `{source}` and `{time}`.
        details: template "eventLog.details" = "{level} \u{b7} {source} \u{b7} {time}";
        none: "eventLog.none" = "No events.";
        /// The label of the level filter.
        filter: "eventLog.filter" = "Show";
        /// The filter choice that shows every event.
        all_events: "eventLog.allEvents" = "All Events";
        /// The filter choice that shows warnings and errors.
        warnings_and_errors: "eventLog.warningsAndErrors" = "Warnings and Errors";
        /// The filter choice that shows errors only.
        errors_only: "eventLog.errorsOnly" = "Errors Only";
        /// The command that clears the log.
        clear_all: "eventLog.clearAll" = "Clear All";
        error_count: count "eventLog.errorCount" = "{n} error" | "{n} errors";
        warning_count: count "eventLog.warningCount" = "{n} warning" | "{n} warnings";
        message_count: count "eventLog.messageCount" = "{n} message" | "{n} messages";
        success_count: count "eventLog.successCount" = "{n} success" | "{n} successes";
    }
}

impl EventWords {
    /// What `repeated` puts before and after the message for the count written as `count`, for a line that styles
    /// the message by itself: a translation may place the count on either side.
    pub(super) fn repeated_around(&self, count: &str) -> (String, String) {
        let template = self.repeated.as_str();
        let (before, after) = template.split_once("{message}").unwrap_or(("", template));
        let fill = |part: &str| WordTemplate::new(part).fill(&[("count", count)]);
        (fill(before), fill(after))
    }
}

craft_ui::words! {
    /// The words of the undo list.
    pub struct UndoWords {
        /// The name of the list of actions.
        list: "undoList.list" = "Undo History";
        cancel: "undoList.cancel" = "Cancel";
        actions: count "undoList.actions" = "Undo {n} Action" | "Undo {n} Actions";
    }
}
