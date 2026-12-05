mod compat;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use compat::{CompatConfig, run_compat};

const USAGE: &str = "\
Usage: craft-compat --consumer <path> --target-pkg <package> [options]
  --revision <ref>  Compare the working tree (HEAD, default) or a Git revision
  --skip-baseline   Run only the candidate and report an unverified result
  --json            Write the report to stdout
  --output <path>   Write the report to a file
  --help            Show this help";

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1).peekable();
    if args.peek().is_some_and(|first| first == "--help" || first == "-h") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    match parse(args).and_then(|config| root().and_then(|root| run_compat(&root, config))) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn root() -> Result<PathBuf, String> {
    // Test archives can run from a different checkout than the one that built the binary.
    let cwd = std::env::current_dir().map_err(|error| format!("cannot read the current directory: {error}"))?;
    let build_root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().and_then(Path::parent);
    cwd.ancestors()
        .chain(build_root)
        .find(|path| path.join("Cargo.toml").is_file() && path.join("crates/xtask/Cargo.toml").is_file())
        .map(Path::to_path_buf)
        .ok_or_else(|| "cannot locate the craft-libs workspace root".into())
}

fn value(args: &mut impl Iterator<Item = OsString>, option: &str) -> Result<OsString, String> {
    args.next().filter(|value| !value.is_empty() && !value.to_string_lossy().starts_with('-')).ok_or_else(|| format!("{option} requires a value"))
}

fn text(args: &mut impl Iterator<Item = OsString>, option: &str) -> Result<String, String> {
    value(args, option)?.into_string().map_err(|_| format!("{option} requires UTF-8"))
}

fn parse(mut args: impl Iterator<Item = OsString>) -> Result<CompatConfig, String> {
    let mut config = CompatConfig {
        candidate_revision: "HEAD".into(),
        consumer: PathBuf::new(),
        target_package: String::new(),
        skip_baseline: false,
        json_output: false,
        output_file: None,
    };
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--consumer") => config.consumer = value(&mut args, "--consumer")?.into(),
            Some("--target-pkg") => config.target_package = text(&mut args, "--target-pkg")?,
            Some("--revision") => config.candidate_revision = text(&mut args, "--revision")?,
            Some("--output") => config.output_file = Some(value(&mut args, "--output")?.into()),
            Some("--json") => config.json_output = true,
            Some("--skip-baseline") => config.skip_baseline = true,
            _ => return Err(format!("unknown argument {}\n{USAGE}", arg.to_string_lossy())),
        }
    }
    if config.consumer.as_os_str().is_empty() || config.target_package.is_empty() {
        return Err(format!("--consumer and --target-pkg are required\n{USAGE}"));
    }
    Ok(config)
}
