use std::ffi::OsString;

/// Read-only environment lookup abstraction so unit tests can exercise env-dependent
/// behavior without calling `unsafe` `std::env::set_var` under Rust 2024.
pub(crate) trait Env {
    fn var_os(&self, key: &str) -> Option<OsString>;
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct SystemEnv;

impl Env for SystemEnv {
    fn var_os(&self, key: &str) -> Option<OsString> {
        std::env::var_os(key)
    }
}

#[cfg(test)]
#[derive(Clone, Debug, Default)]
pub(crate) struct TestEnv {
    vars: std::collections::BTreeMap<String, OsString>,
}

#[cfg(test)]
impl TestEnv {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn with_var(mut self, key: impl Into<String>, value: impl Into<OsString>) -> Self {
        self.vars.insert(key.into(), value.into());
        self
    }
}

#[cfg(test)]
impl Env for TestEnv {
    fn var_os(&self, key: &str) -> Option<OsString> {
        self.vars.get(key).cloned()
    }
}
