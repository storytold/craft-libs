//! `themecraft-cli`: list and run theme commands, check theme files, print the JSON Schema.
//!
//! Exit codes: 0 ok, 1 failed, 2 usage. Text by default, `--json` for pretty JSON on stdout;
//! failures are `error: <code>: <detail>` on stderr.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod args;
mod automation;
mod error;
mod mcp;
mod output;

use std::ffi::OsString;
use std::io::Write;

use clap::Parser;
use clap::error::ErrorKind;
use craft_theme_store::SuiteDir;

use args::{Cli, Command};
use error::Error;

/// Runs the command line `args` (without the program name) on the user's theme library; the exit code.
pub fn run<I, T>(args: I, out: &mut dyn Write, err: &mut dyn Write) -> i32
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    run_in(&SuiteDir::resolve(false), args, out, err)
}

/// [`run`] on the theme library in `dir`.
pub fn run_in<I, T>(dir: &SuiteDir, args: I, out: &mut dyn Write, err: &mut dyn Write) -> i32
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    let argv = std::iter::once(OsString::from("themecraft-cli")).chain(args.into_iter().map(Into::into));
    let cli = match Cli::try_parse_from(argv) {
        Ok(cli) => cli,
        Err(e) => {
            let shown = matches!(e.kind(), ErrorKind::DisplayHelp | ErrorKind::DisplayVersion);
            let _ = if shown { write!(out, "{e}") } else { write!(err, "{e}") };
            return if shown { 0 } else { 2 };
        }
    };
    let result = match &cli.command {
        Command::Commands { id, filter, json } => automation::commands(out, id.as_deref(), filter.as_deref(), *json),
        Command::Run { cmd, params, json } => automation::run(out, err, dir, cmd, params, *json),
        Command::Check { files, json } => automation::check(out, files, *json),
        Command::Schema => automation::schema(out),
        Command::Mcp(mcp) => mcp::serve(dir, mcp),
    };
    match result {
        Ok(()) => 0,
        Err(e) => {
            // A failed command already printed its error lines.
            let text = e.to_string();
            if !text.is_empty() {
                let _ = if matches!(e, Error::Usage(_)) { writeln!(err, "error: usage: {text}") } else { writeln!(err, "{text}") };
            }
            e.code()
        }
    }
}
