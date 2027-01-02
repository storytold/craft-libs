//! Threads whose start panics when the system can start no more.

use std::sync::LazyLock;
use std::thread::{self, Scope, scope as scoped, spawn as start};

pub fn load() {
    std::thread::spawn(|| read());
    thread::spawn(read);
    start(read);
}

pub fn load_all(jobs: Vec<fn()>) -> Vec<thread::JoinHandle<()>> {
    jobs.into_iter().map(thread::spawn).collect()
}

pub fn halves(data: &mut [u8]) {
    let (left, right) = data.split_at_mut(8);
    thread::scope(|s| {
        s.spawn(|| fill(left));
        let same = &s;
        same.spawn(|| {
            s.spawn(|| fill(right));
        });
    });
    scoped(|s| {
        let done = vec![s.spawn(read)];
        rayon::scope(|s| s.spawn(|_| read()));
        s.spawn(read);
        if let Some(s) = next() {
            s.spawn(read);
        } else {
            s.spawn(read);
        }
    });
}

fn start_in<'scope>(workers: &'scope Scope<'scope, '_>) {
    workers.spawn(read);
    Scope::spawn(workers, read);
    let more = |s: &'scope thread::Scope<'scope, '_>| s.spawn(read);
}

static WORKER: LazyLock<thread::JoinHandle<()>> = LazyLock::new(|| thread::spawn(read));

struct Pool;

impl Pool {
    fn grow(&self) {
        thread::spawn(read);
    }
}

trait Grows {
    fn grow(&self) {
        thread::spawn(read);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_thread_reads() {
        std::thread::spawn(super::read).join().unwrap();
    }
}

#[cfg(not(test))]
fn after_the_tests() {
    std::thread::spawn(read);
}

#[cfg(any(test, windows))]
fn on_one_system<'scope>(scope: &'scope Scope<'scope, '_>) {
    <thread::Scope<'_, '_>>::spawn(scope, read);
}

mod nested {
    use std::thread;
    use thread::spawn;

    fn load() {
        spawn(read);
        super::spawn(read);
    }
}

#[cfg(not(feature = "testing"))]
mod chosen {
    #[cfg(not(target_arch = "wasm32"))]
    use std::thread;
    #[cfg(target_arch = "wasm32")]
    use web_threads as thread;

    const START: fn() = || {
        thread::spawn(read);
    };
}

mod renamed {
    use std::thread as workers;
    use workers::spawn as launch;

    fn load() -> bool {
        use std::sync as workers;
        launch(read);
        matches!(std::thread::spawn(read).join(), Ok(_))
    }
}

mod platform {
    #[cfg(windows)]
    use std::mem::drop as launch;
    #[cfg(unix)]
    use std::thread::spawn as launch;

    fn load() {
        launch(work);
    }
}

fn parenthesized_scope() {
    (std::thread::scope)(|s| s.spawn(read));
}

fn repeated_values() {
    let values = vec![value; std::thread::spawn(count).join().unwrap()];
}

impl Pool {
    const START: fn() = || {
        std::thread::spawn(read);
    };
}

trait Starts {
    const START: fn() = || {
        std::thread::spawn(read);
    };
}

fn choose(job: Job) {
    match job {
        Job::Read => {
            std::thread::spawn(read);
        }
        _ => {}
    }
}
