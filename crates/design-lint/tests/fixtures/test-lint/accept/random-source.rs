//! Random values from the system with their error handled, and the time and the process id where they may repeat.

use std::collections::HashMap;
use std::hash::RandomState;
use std::time::{Instant, SystemTime};

fn token() -> Result<String, Error> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(Error::io)?;
    let seed = getrandom::u64()?;
    let Ok(salt) = getrandom::u64() else { return Err(Error::Random) };
    let _ = getrandom::u32()?;
    Ok(encode(&bytes, seed, salt))
}

fn or_end() -> u64 {
    let a = getrandom::u64().unwrap_or_else(|e| panic!("no random numbers: {e}"));
    let b = getrandom::u64().unwrap_or_else(|_| {
        log::error!("no random numbers");
        std::process::exit(1)
    });
    a ^ b
}

fn map() -> HashMap<u32, u32, RandomState> {
    HashMap::with_hasher(RandomState::new())
}

fn temp_name(name: &str) -> String {
    let stamp = SystemTime::now();
    format!(".{name}.{stamp:?}.{}.tmp", std::process::id())
}

fn record(id: &str) -> Record {
    let pid = std::process::id();
    let process_id = pid;
    Record { id: id.to_owned(), pid, process_id: std::process::id(), started: SystemTime::now() }
}

fn aged(entry: &Entry) -> bool {
    let now = SystemTime::now();
    let age = entry.age(now);
    let key = entry.key();
    let now = key.len();
    let id = now;
    list.update(SystemTime::now());
    age > LIMIT && id > 0
}

fn replaced() -> u64 {
    let mut value = unix_now();
    value = getrandom_or_error();
    let seed = value;
    seed
}

fn text() -> String {
    let now = SystemTime::now();
    let id = format!("{{now}}");
    id
}

fn literal_text() {
    let now = SystemTime::now();
    let id = format!("{}", "{now}");
    let key = concat!("{now}", "-key");
    set_token(format!("{now}", now = 5));
}

fn token_beside_a_future() -> Result<u64, getrandom::Error> {
    let started = async {
        return SystemTime::now();
    };
    watch(started);
    getrandom::u64()
}

fn waits() {
    let deadline = Instant::now() + WAIT;
    let key = deadline;
}

fn made(existing: u64) {
    let (id, created_at) = (existing, SystemTime::now());
    let key = stringify!(SystemTime::now());
}

fn other_branch() -> Result<u64, Error> {
    let mut stamp = 0;
    if fixed() {
        stamp = unix_now();
    } else {
        let seed = stamp;
    }
    getrandom::u64().map_or_else(|e| Err(Error::io(e)), |n| Ok(n + 1))
}

mod clock {
    use crate::scheduler as process;

    fn next_id() -> u64 {
        process::next()
    }
}

fn on_the_bus() -> String {
    // random/source: allow(the token only has to be unique on this connection)
    let token = format!("app_{}", std::process::id());
    token
}

// random/source: allow(the values only have to differ inside this process)
fn whole_function() {
    let id = std::process::id();
    let key = RandomState::new();
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_folder_of_its_own() {
        let id = std::process::id();
        let _ = getrandom::fill(&mut [0; 4]);
        assert!(id > 0);
    }
}

fn replaced_in_a_block() -> Result<u64, Error> {
    let mut source = unix_now();
    {
        source = getrandom::u64()?;
    }
    let seed = source;
    Ok(seed)
}

fn test_setup() {
    let seed = {
        #[cfg(test)]
        let stamp = unix_now();
        1
    };
}

fn simulated() {
    use crate::simulation::RandomState;

    let state = crate::simulation::RandomState::new();
    let fallback = RandomState::default();
}

fn replaced_in_branches(first: bool, second: bool) -> Result<u64, getrandom::Error> {
    let mut stamp = u64::from(std::process::id());
    if first || stamp == 0 {
        stamp = 1;
    } else {
        stamp = 2;
    }
    let seed = stamp;

    let mut draw = getrandom::u64();
    let _ = draw?;
    match second {
        true => draw = Ok(3),
        false => draw = Ok(4),
    }
    Ok(seed + draw.unwrap_or_default())
}

fn keep_error() -> Result<u64, getrandom::Error> {
    let draw = getrandom::u64().or_else(|_| Err(getrandom::Error::UNSUPPORTED))?;
    Ok(draw)
}

fn abort_on_error() -> u64 {
    getrandom::u64().unwrap_or_else(|_| {
        use std::process::abort as stop;
        stop()
    })
}

fn conditional_arm(on: bool) -> u64 {
    let mut stamp = u64::from(std::process::id());
    match on || stamp == 0 {
        #[cfg(windows)]
        true => stamp = 1,
        _ => stamp = 2,
    }
    let seed = stamp;
    seed
}

fn clock_in_tests(on: bool) {
    struct Data {
        #[cfg(test)]
        stamp: u32,
    }

    let _seed = match on {
        #[cfg(test)]
        true => std::process::id(),
        _ => 0,
    };
    let _key = Data {
        #[cfg(test)]
        stamp: std::process::id(),
    };
}

fn return_missing() -> Option<u64> {
    let a = getrandom::u64()
        .map_or_else(
            |_| {
                return Err(getrandom::Error::UNSUPPORTED);
            },
            Ok,
        )
        .ok()?;
    let b = getrandom::u64().map_or_else(|_| { return None }, Some)?;
    Some(a ^ b)
}

fn hidden_imports() {
    use getrandom::fill as draw;
    use std::process::id as source;
    let source = || 7_u32;
    let id = source();
    let draw = |bytes: &mut [u8]| bytes.len();
    let _ = draw(&mut [0]);
}

fn named_argument() {
    let message = format!("{token}", token = std::process::id());
    eprintln!("{token}", token = std::process::id());
}

fn swapped_results(more: impl Iterator<Item = u64>) -> Result<u64, getrandom::Error> {
    let mut a = getrandom::u64();
    let mut b = getrandom::u32().map(u64::from);
    for _ in more {
        let c = a;
        a = b;
        b = c;
    }
    Ok(a? ^ b?)
}

fn error_passed_on() -> Result<u64, getrandom::Error> {
    let a = getrandom::u64().map_or_else(Err, Ok)?;
    Ok(a)
}

fn names_inside_the_value(list: &[u32], mut rest: Vec<u32>, chosen: Option<u32>) {
    let stamp = std::process::id();
    let id = {
        let stamp = 0_u32;
        stamp
    };
    let key = list.iter().map(|stamp| stamp + 1).max();
    let salt = match chosen {
        Some(stamp) => stamp,
        None => 0,
    };
    let nonce = if let Some(stamp) = chosen { stamp } else { 0 };
    let seed = {
        let mut sum = 0;
        for stamp in list {
            sum += stamp;
        }
        while let Some(stamp) = rest.pop() {
            sum += stamp;
        }
        sum
    };
    eprintln!("{stamp}");
}

fn each_turn(more: impl Iterator<Item = u64>) {
    let mut stamp = 0;
    for next in more {
        stamp = next;
        let id = stamp;
        stamp = unix_now();
    }
}
