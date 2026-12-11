use clap::{Args, Parser, Subcommand, ValueEnum};
use craft_theme_automation::args::AutomationArgs;

/// ThemeCraft's theme commands for agents and scripts.
#[derive(Parser, Debug)]
#[command(name = "themecraft-cli", version, about)]
pub(crate) struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand, Debug)]
pub(crate) enum Command {
    /// List the command ids with their effect and title; with an ID, its params and effect
    Commands {
        /// The command to describe
        #[arg(conflicts_with = "filter")]
        id: Option<String>,
        /// Only commands whose id or title contains TEXT
        #[arg(long, value_name = "TEXT")]
        filter: Option<String>,
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Run commands in order on your theme library; stops at the first error
    Run {
        /// A command id; repeat for several
        #[arg(long = "cmd", value_name = "ID", required = true)]
        cmd: Vec<String>,
        /// A JSON object of params, one per --cmd in order; default {}
        #[arg(long = "params", value_name = "JSON")]
        params: Vec<String>,
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Validate theme files and list their contrast warnings
    Check {
        /// Theme files
        #[arg(required = true)]
        files: Vec<String>,
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Print the theme-file JSON Schema
    Schema,
    /// Serve MCP on stdio
    Mcp(McpArgs),
}

#[derive(Args, Debug)]
pub(crate) struct McpArgs {
    /// Never use the open window
    #[arg(long, conflicts_with = "when_closed")]
    pub headless: bool,
    /// What to do while agents may use ThemeCraft but it is closed
    #[arg(long, value_enum, value_name = "MODE")]
    pub when_closed: Option<WhenClosed>,
    #[command(flatten)]
    pub automation: AutomationArgs,
}

#[derive(ValueEnum, Clone, Copy, Debug)]
pub(crate) enum WhenClosed {
    Launch,
    Headless,
    Error,
}
