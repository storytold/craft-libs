//! Threads whose failed start is handled, threads of tests, and the `spawn` of other libraries.

use std::process::Command;
use std::thread;

use tokio::task::spawn;

#[cfg(test)]
use std::thread::spawn as start;

pub fn load() -> std::io::Result<()> {
    thread::Builder::new().name("load".to_owned()).spawn(read)?;
    Command::new("tool").spawn()?;
    spawn(async { read() });
    start(read);
    pool::thread::spawn(read);
    Ok(())
}

pub fn halves(data: &mut [u8]) {
    let (left, right) = data.split_at_mut(8);
    thread::scope(|s| {
        if thread::Builder::new().spawn_scoped(s, || fill(left)).is_err() {
            fill(left);
        }
        rayon::scope(|s| s.spawn(|_| fill(right)));
        for s in pools() {
            s.spawn(read);
        }
        match pool() {
            Some(s) => s.spawn(read),
            None => {}
        }
        if let Some(s) = pool() {
            s.spawn(read);
        }
        let s = pool();
        s.spawn(read);
    });
}

fn on_pool(s: &rayon::Scope<'_>) {
    s.spawn(|_| read());
}

pub fn watch() {
    // thread/spawn: allow(the program cannot run without its watcher)
    thread::spawn(read);
    #[cfg(test)]
    thread::spawn(read);
}

#[cfg(all(feature = "testing", any(test, target_os = "linux")))]
mod trials {
    fn a_thread_reads() {
        std::thread::spawn(super::read);
    }
}

mod blocking {
    use std::thread::{scope, spawn as start};

    // thread/spawn: allow(the caller catches the panic)
    pub fn load() {
        start(read);
        scope(|s| {
            s.spawn(read);
        });
    }

    pub fn load_on_a_pool() {
        let scope = rayon::scope;
        scope(|s| s.spawn(|_| read()));
    }
}

mod pooled {
    use std::thread::spawn as start;

    // thread/spawn: allow(the caller catches the panic)
    fn load() {
        start(read);
    }

    mod inner {
        use pool::start;

        fn load() {
            start(read);
        }
    }

    fn load_on_a_pool() {
        fn start(work: fn()) {}
        start(read);
    }
}

struct Pool;

impl Pool {
    #[cfg(test)]
    const START: fn() = || {
        std::thread::spawn(read);
    };

    #[cfg(any(test, feature = "testing"))]
    fn grow(&self) {
        thread::spawn(read);
    }
}

trait Grows {
    #[cfg(test)]
    const START: fn() = || {
        std::thread::spawn(read);
    };

    #[cfg(test)]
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

pub fn after_the_tests(spawn: fn(fn())) {
    spawn(read);
}

fn glob_shadowed() {
    use rayon::scope;
    use std::thread::*;

    fn spawn(work: fn()) {
        work();
    }

    spawn(read);
    scope(|s| s.spawn(|_| read()));
}

fn own_scope() {
    use std::thread::scope;

    (<Pool>::scope)(|s| s.spawn(read));
}

fn printed_call() -> &'static str {
    let tokens = quote!(prepare(); std::thread::spawn(read););
    stringify!(std::thread::spawn(read))
}

fn hooks() -> Hooks {
    Hooks {
        #[cfg(test)]
        run: || {
            std::thread::spawn(read);
        },
    }
}

fn choose(job: Job) {
    match job {
        #[cfg(test)]
        Job::Test => {
            std::thread::spawn(read);
        }
        _ => {}
    }
}

mod worker_alias {
    use std::thread as workers;

    mod child {
        mod workers {
            pub fn spawn(work: fn()) {
                work();
            }
        }

        fn run(work: fn()) {
            workers::spawn(work);
        }
    }
}
