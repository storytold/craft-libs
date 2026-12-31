//! The threads that take jobs from the desk, and what the two kinds of workers have in common.

use std::io::{self, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, sync_channel};

use serde::Serialize;
use serde::de::DeserializeOwned;
use sidecraft_guard::{End, Input, Limits, Record, count};

use crate::desk::{Desk, Failure, Lane, Running, Task};
use crate::log::Entry;
use crate::settings::Settings;
use crate::store::Store;
use crate::{download, engine, work};

/// Starts a thread for each lane. The receiver disconnects when both have ended, which they do after the
/// desk has closed.
pub fn start(desk: &Arc<Desk>, store: &Arc<Store>, settings: &Settings, data: &Path) -> io::Result<Receiver<()>> {
    let (alive, ended) = sync_channel::<()>(1);
    for lane in [Lane::Pictures, Lane::Downloads] {
        let (desk, store, alive) = (Arc::clone(desk), Arc::clone(store), alive.clone());
        let (settings, data) = (settings.clone(), data.to_owned());
        // lint: allow unbounded-threads there are two lanes
        std::thread::Builder::new().name(format!("{lane:?}")).spawn(move || {
            while desk.is_open() {
                if let Some(running) = desk.next(lane) {
                    let number = running.number;
                    // a panic must not leave the job running, or end the lane for the jobs after it
                    let run = std::panic::AssertUnwindSafe(|| run(&desk, &store, &settings, &data, running));
                    if std::panic::catch_unwind(run).is_err() {
                        desk.end(number, Err(crashed()));
                    }
                }
            }
            drop(alive);
        })?;
    }
    Ok(ended)
}

fn run(desk: &Desk, store: &Store, settings: &Settings, data: &Path, running: Running) {
    let number = running.number;
    let mut changed = None;
    let outcome = match &running.task {
        Task::Segment { picture, prompt } => {
            let model = engine::segment().and_then(|engine| engine.model()).and_then(|id| store.find(&id));
            let folder = model.map_or_else(|| data.to_owned(), |model| store.folder(model));
            let files = model.map(|model| model.files.clone()).unwrap_or_default();
            let mask = work::segment(desk, settings, &folder, files, &running, picture, prompt);
            changed = model.filter(|_| matches!(&mask, Err(failure) if failure.word == work::CHANGED));
            mask.map(Some)
        }
        Task::Install { model } => download::install(desk, store, settings, &running, model).map(|()| None),
    };
    // an app that sees the end can use the memory of the picture at once
    drop(running);
    if let Some(model) = changed {
        // until `end` the job uses the model, also when it was canceled, so nothing installs or removes it now
        store.forget(model);
        desk.note(&Entry::ModelChanged);
    }
    desk.end(number, outcome);
}

/// Runs this program as a worker for a job, with `folder` as its current folder.
pub fn work(
    argument: &str,
    folder: &Path,
    running: &Running,
    limits: &Limits,
    input: Input,
    take: impl FnMut(Record),
) -> io::Result<End> {
    let mut command = Command::new(std::env::current_exe()?);
    // what a worker prints about a failure can have a path in it
    command.arg(argument).current_dir(folder).stderr(Stdio::null());
    sidecraft_guard::work(&mut command, limits, &running.stop, input, take)
}

/// The failure of a worker that ended without a word.
pub fn crashed() -> Failure {
    let text = "The part of SideCraft that does the work stopped unexpectedly. Try again.";
    Failure { word: "the worker stopped unexpectedly", text: text.to_owned() }
}

/// What the end of a worker means. `error` is what it said, and `done` whether it said that it was done. The
/// log gets the code or the signal of a worker that stopped unexpectedly.
pub fn ended(
    desk: &Desk,
    running: &Running,
    end: io::Result<End>,
    limits: &Limits,
    error: Option<String>,
    done: bool,
) -> Result<(), Failure> {
    let (number, kind) = (running.number, running.task.kind());
    let end = end.map_err(|e| {
        desk.note(&Entry::WorkerFailed { number, kind, code: e.raw_os_error() });
        crashed()
    })?;
    if let Some(reason) = end.reason(limits) {
        let word = match end {
            End::TimeUp => "too slow",
            End::Quiet => "the worker hung",
            _ => "too much memory",
        };
        return Err(Failure { word, text: format!("The work was stopped, because {reason}.") });
    }
    match (end, error) {
        (End::Exit(Some(0)), Some(text)) => Err(Failure { word: "failed", text }),
        (End::Exit(Some(0)), None) if done => Ok(()),
        (End::Stopped, _) => Err(Failure { word: "stopped", text: "The job was stopped.".to_owned() }),
        _ => {
            desk.note(&Entry::WorkerEnded { number, kind, end });
            Err(crashed())
        }
    }
}

/// Writes the length of `head` as JSON, and then the JSON.
pub fn write_head(to: &mut dyn Write, head: &impl Serialize) -> io::Result<()> {
    let head = serde_json::to_vec(head)?;
    to.write_all(&u32::try_from(head.len()).map_err(io::Error::other)?.to_le_bytes())?;
    to.write_all(&head)
}

/// Reads what [`write_head`] wrote, at most `most` bytes.
pub fn read_head<T: DeserializeOwned>(from: &mut dyn Read, most: usize) -> io::Result<T> {
    let mut length = [0u8; 4];
    from.read_exact(&mut length)?;
    let length = usize::try_from(u32::from_le_bytes(length)).map_err(io::Error::other)?;
    let mut head = vec![0u8; count(length, most).map_err(io::Error::other)?];
    from.read_exact(&mut head)?;
    Ok(serde_json::from_slice(&head)?)
}

#[cfg(test)]
mod tests {
    use craft_runner::protocol::JobState;

    use super::*;
    use crate::desk::tests::{desk, hold_log, picture, segment, settings, wait_for_end};
    use crate::store::tests::Place;

    /// This version of the program has no engine, so the job fails without a worker.
    #[test]
    fn an_app_that_sees_the_end_can_use_the_memory_of_the_picture() {
        let place = Place::new("lane-memory");
        // the space of one picture
        let settings = Settings { pictures: 125, pictures_each: 125, ..settings() };
        let desk = desk(&place, settings.clone());
        let store = Store::open(&place.0, &settings).unwrap();
        picture(&desk, "a").unwrap();
        let job = segment(&desk, "a").unwrap();
        let running = desk.next(Lane::Pictures).unwrap();
        std::thread::scope(|scope| {
            // the lane's thread stops at the log, right after the job has ended
            let log = hold_log(&desk);
            scope.spawn(|| run(&desk, &store, &settings, &place.0, running));
            wait_for_end(&desk, &job);
            // a failure here lets go of the log, so the lane's thread ends
            assert_eq!(desk.progress(&job).unwrap().state, JobState::Failed);
            desk.close_picture("a");
            let next = picture(&desk, "b");
            drop(log);
            assert!(next.is_ok(), "the lane still has the first picture");
        });
    }
}
