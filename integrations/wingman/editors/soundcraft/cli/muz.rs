//! Native CLI score input and dispatch; saving and bouncing remain session operations.
use super::{CliError, Engine, EngineArgs, finish, json, load_engine, print_json};
use clap::Subcommand;
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
};

#[derive(Subcommand)]
pub(crate) enum MuzAction {
    /// Compile a score and print its voice, note and duration summary as JSON
    Check {
        /// A UTF-8 .muz file, or - to read standard input
        file: PathBuf,
        /// Print the score summary on one JSON line
        #[arg(long)]
        compact: bool,
    },
    /// Create instrument tracks from a score; use --save to keep the session or --bounce to write audio
    Apply {
        /// A UTF-8 .muz file, or - to read standard input
        file: PathBuf,
        /// Absolute start in musical ticks (960 per quarter note)
        #[arg(long, default_value_t = 0)]
        at_tick: u64,
        #[command(flatten)]
        engine: EngineArgs,
    },
}

fn score_text(path: &Path, reader: impl Read) -> Result<String, CliError> {
    let max = soundcraft_engine::cmd::MAX_MUZ_SOURCE_BYTES;
    let mut bytes = Vec::new();
    let err = |source| CliError::File { path: path.to_owned(), source };
    reader.take(max as u64 + 1).read_to_end(&mut bytes).map_err(err)?;
    if bytes.len() > max {
        return Err(err(std::io::Error::new(std::io::ErrorKind::InvalidData, "score exceeds 64 KiB")));
    }
    String::from_utf8(bytes).map_err(|e| err(std::io::Error::new(std::io::ErrorKind::InvalidData, e)))
}

pub(crate) fn run(action: &MuzAction, out: &mut dyn Write, err: &mut dyn Write) -> Result<(), CliError> {
    let file = match action {
        MuzAction::Check { file, .. } | MuzAction::Apply { file, .. } => file,
    };
    let source = if file == Path::new("-") {
        score_text(file, std::io::stdin().lock())?
    } else {
        score_text(file, std::fs::File::open(file).map_err(|source| CliError::File { path: file.clone(), source })?)?
    };
    match action {
        MuzAction::Check { compact, .. } => print_json(out, &Engine::default().execute("muz.check", &json!({"source":source}))?, *compact),
        MuzAction::Apply { at_tick, engine, .. } => {
            let mut e = load_engine(engine, err)?;
            let result = e.execute("muz.apply", &json!({"source":source,"at_tick":at_tick}))?;
            print_json(out, &result, engine.compact);
            finish(&mut e, engine, out)?;
        }
    }
    Ok(())
}
