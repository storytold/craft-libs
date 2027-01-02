// Copyright 2019 the SimpleCSS Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Warnings

use std::cell::RefCell;
use std::fmt::Write;
use std::sync::Once;

// Craft patch (warnings read in the test): Capture parser warnings on each test's thread.
thread_local! {
    static MESSAGES: RefCell<String> = const { RefCell::new(String::new()) };
}

struct WarningLogger;

impl log::Log for WarningLogger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() <= log::Level::Warn && metadata.target().starts_with("simplecss")
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            MESSAGES.with(|messages| {
                writeln!(messages.borrow_mut(), "{}: {}", record.level(), record.args()).unwrap();
            });
        }
    }

    fn flush(&self) {}
}

fn warnings(input: &str) -> String {
    static LOGGER: WarningLogger = WarningLogger;
    static INSTALL: Once = Once::new();
    INSTALL.call_once(|| {
        log::set_logger(&LOGGER).unwrap();
        log::set_max_level(log::LevelFilter::Warn);
    });

    MESSAGES.with(|messages| messages.borrow_mut().clear());
    simplecss::StyleSheet::parse(input);
    MESSAGES.with(RefCell::take)
}

#[test]
fn style_01() {
    assert_eq!(warnings("> {}"), "WARN: Selector parsing failed cause unexpected combinator.\n");
}

#[test]
fn style_02() {
    assert_eq!(warnings("@import 'subs.css';"), "WARN: The @import rule is not supported. Skipped.\n");
}
