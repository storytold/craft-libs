//! Random values that another run can have too, and random numbers whose error is dropped.

use std::collections::hash_map::RandomState as Keys;
use std::hash::{BuildHasher as _, Hash as _, Hasher as _};
use std::process;
use std::time::SystemTime;

static SESSION_ID: LazyLock<u32> = LazyLock::new(|| process::id());

fn start() -> u64 {
    Keys::new().build_hasher().finish()
}

fn starts() -> Keys {
    CELL.get_or_init(std::hash::RandomState::default).clone()
}

fn salted() -> [u8; 8] {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let mixed = mix(now as u64);
    let salt = mixed.to_le_bytes();
    salt
}

fn request() -> Request {
    let pid = std::process::id();
    Request { token: format!("app-{pid}"), key: format!("{}", pid), started: pid }
}

fn new_token() -> String {
    let now = SystemTime::now();
    if closed() {
        return format!("{now:?}");
    }
    format!("{:?}", now)
}

fn hashed(name: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    process::id().hash(&mut hasher);
    hasher.write_u64(unix_now());
    let digest = Sha256::new().chain_update(unix_now().to_le_bytes());
    let mut rng = SmallRng::seed_from_u64(unix_now());
    hasher.finish()
}

fn filled(&mut self) {
    let mut nonce = [0; 8];
    nonce.copy_from_slice(&unix_now().to_le_bytes());
    self.seed ^= unix_now();
    nonce[0] = process::id() as u8;
}

fn dropped() -> u64 {
    let mut bytes = [0; 8];
    let _ = getrandom::fill(&mut bytes);
    getrandom::fill(&mut bytes).ok();
    drop(rng.try_fill_bytes(&mut bytes));
    let _: Result<(), _> = getrandom::fill(&mut bytes).map_err(|e| e.to_string());
    let a = getrandom::u64().unwrap_or_default();
    let b = getrandom::u64().ok().unwrap_or(1);
    let c = getrandom::u32().unwrap_or_else(|_| 7);
    a ^ b ^ u64::from(c)
}

fn some_builds() {
    let mut stamp = SystemTime::now();
    if fixed() {
        stamp = FIXED;
    }
    let id = stamp;
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(since) => keep(Seed { seed: since }),
        Err(_) => {}
    }
}

trait Named {
    fn session_id(&self) -> u32 {
        process::id()
    }
}

mod renamed {
    use std::time::SystemTime as Clock;

    fn f() {
        let (made_at, id) = (0, Clock::now());
        HashMap::with_capacity_and_hasher(getrandom::u32().unwrap_or(8), RandomState::new());
    }
}

mod other {
    use crate::Clock;
}

fn of_one_system() {
    let mut stamp = unix_now();
    #[cfg(windows)]
    {
        stamp = 0;
    }
    #[cfg(windows)]
    let stamp = 0;
    let seed = stamp;
    let salt = getrandom::u64().map_or(0, |salt| salt);
    let key = getrandom::u64().map_or_else(|_| 0, |key| key);
}

fn local_result() {
    let draw = getrandom::u64();
    let seed = draw.unwrap_or_default();
}

fn assigned_draw() -> u64 {
    let draw;
    draw = getrandom::u64();
    draw.unwrap_or_default()
}

fn recovered_draw() -> Result<u64, getrandom::Error> {
    getrandom::u64().or_else(|_| Ok(0))
}

fn replaced_error() -> u64 {
    let draw = getrandom::u64().or_else(|_| Err(getrandom::Error::UNSUPPORTED));
    draw.unwrap_or_default()
}

mod scheduler {
    pub fn exit() -> u64 {
        0
    }
}

fn fake_exit() -> u64 {
    use self::scheduler as process;
    getrandom::u64().unwrap_or_else(|_| process::exit())
}

fn hash_calls() {
    use std::hash::{DefaultHasher, Hash};

    let stamp = SystemTime::now();
    let mut hasher = DefaultHasher::new();
    std::hash::Hash::hash(&stamp, &mut hasher);
    Hash::hash(&stamp, &mut hasher);
}

fn eager_fallback() -> Result<u64, getrandom::Error> {
    let first: Result<_, getrandom::Error> = getrandom::u64().or(Ok(0));
    let second = getrandom::u64().or(Err(getrandom::Error::UNSUPPORTED));
    Ok(first? ^ second.unwrap_or_default())
}

fn formatted() {
    let now = SystemTime::now();
    let id = std::format!("{now:?}");
    let key = format!("{made}", made = now);
    let token = {
        let mut text = String::new();
        write!(text, "{now:?}")?;
        text
    };
}

fn later_token() -> impl Future<Output = u64> {
    let started = async { return 1 };
    async {
        started.await;
        return unix_now();
    }
}

fn next_turn(mut more: impl Iterator<Item = u64>) {
    let (mut first, mut stamp) = (0, 0);
    loop {
        let token = first;
        first = stamp;
        stamp = unix_now();
    }
    let mut last = 0;
    while more.next().is_some() {
        let salt = last;
        last = unix_now();
    }
    let mut earlier = 0;
    for _ in more {
        let nonce = earlier;
        earlier = unix_now();
    }
}

fn named_argument() {
    let stamp = process::id();
    let message = format!("{stamp}", stamp = 0);
    println!("{stamp}", stamp = 0);
    let id = stamp;
}

fn closure_clock() {
    let clock = || unix_now();
    let id = clock();
}

fn outer_names(chosen: Option<u32>) {
    let stamp = process::id();
    let id = {
        for stamp in 0..2 {
            println!("{stamp}");
        }
        stamp
    };
    let key = if let Some(stamp) = chosen { stamp } else { stamp };
    let salt = {
        #[cfg(windows)]
        let stamp = 0;
        stamp
    };
}
