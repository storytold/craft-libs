# craft-runner

`craft-runner` lets a Craft app give jobs to a runner. A runner is an optional program on the same computer. The one job type now is `segment`: it finds an object in a picture from clicks or a short description and gives a mask. The app and the runner talk over [`craft-ipc`](../ipc/README.md). The messages are in [PROTOCOL.md](PROTOCOL.md).

The crate has no user interface, no async runtime and no models, and it does not contain a runner.

**The client is native only.** The module `protocol` builds for `wasm32-unknown-unknown`. `Runner` and the rest do not exist there.

## Use

```rust,no_run
use craft_runner::protocol::{Click, Prompt};
use craft_runner::{Job, Runner, RunnerError, RunnerOptions, Segmented};

fn start() -> Runner {
    Runner::new(RunnerOptions::new("my-app", "1.0.0"))
}

fn find_object(runner: &Runner, w: u32, h: u32, rgba: Vec<u8>, x: f32, y: f32) -> Result<Job<Segmented>, RunnerError> {
    let picture = runner.picture(w, h, w * 4, rgba)?;
    Ok(runner.segment(&picture, Prompt::Clicks(vec![Click::include(x, y)])))
}

fn draw(job: &Job<Segmented>) {
    match job.take() {
        Some(Ok(found)) => println!("{} pixels from {:?}", found.mask.pixels().len(), found.origin.model),
        Some(Err(RunnerError::NotInstalled)) => println!("offer to get a runner"),
        Some(Err(err)) => println!("{err}"),
        None => println!("{:?}", job.status()),
    }
}
```

- Every method of `Runner` returns at once. A method that needs the runner returns a `Job`, and a thread of the crate does the work. `Runner::picture` only checks the pixels, so it returns the handle or the error directly. Look at the job when the app draws, and set `RunnerOptions::on_change` to ask for a new frame when a job changes. `Job::wait` waits, so do not call it on the thread that draws.
- `Runner::look` tells whether a runner is there: `NotInstalled`, `NotRunning`, `Ready` with its job types, `TooOld` or `TooNew`. It starts nothing. A job starts the installed runner unless `RunnerOptions::start_on_demand` is off.
- `Job::cancel` ends the job for the app at once. Dropping a job cancels it too, except the installation or removal of a model.
- A runner that stops ends its jobs with `RunnerError::Lost`. The next job looks for a runner again.
- A picture is sent with its first job and is used again by the next ones. When an app uses more than 4 pictures, the runner can release the ones that were used longest ago and have no job; such a picture is sent again with its next job. A picture is released for good when its handle and its jobs are gone. A picture can have at most 256 MiB, and at most 8 pictures can have jobs that have not ended; a job with a ninth ends with `RunnerError::Refused` and the code `busy`. A handle works only with the `Runner` that made it.
- `Segmented::origin` says which model or service did the work and whether anything left the computer. Show this to the person.
- `Runner::install_model` and `Runner::remove_model` are for an action of a person. Scripts, plug-ins and AI agents must not reach them.

An answer from the runner must come within 30 seconds (`RunnerOptions::answer_timeout`). A picture or a mask gets 1 more second for each 8 MiB. A job itself has no time limit.

## Tests of an app

The feature `testing` has `testing::StandInRunner`, a runner inside the test process that needs no model. `StandInRunner::options` gives the options for a `Runner` that finds it. It can hold its jobs, stop, speak another protocol version and miss its model.
