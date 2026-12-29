//! Stores that keep a sign-in in memory and fail where a test says so.
use craft_artcraft_account::{Account, Error, ErrorKind, SavedSignIn, Secret, SignInStore};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// A sign-in of the account the stand-in service knows.
pub fn sign_in_of(session: &str) -> SavedSignIn {
    SavedSignIn::new(Account::new("user_1", "mira"), Secret::new(session))
}

/// Holds one sign-in. Its default never fails.
#[derive(Default)]
pub struct TestStore {
    held: Mutex<Option<SavedSignIn>>,
    /// Set while a change runs.
    changing: AtomicBool,
    /// The answers to the next calls: true refuses. No answers left means yes.
    reads: Mutex<Vec<bool>>,
    writes: Mutex<Vec<bool>>,
    /// Always given back in place of the held value.
    pub shadow: Option<&'static str>,
    /// What an app that takes no lock saves right after every write.
    pub other_app: Option<&'static str>,
    /// The next write removes the held value and then fails.
    pub loses_next: AtomicBool,
    pub lock: Lock,
}

/// What [`SignInStore::exclusive`] does.
#[derive(Default)]
pub enum Lock {
    #[default]
    Works,
    /// Refuses, with a message that repeats what the store holds.
    Refuses,
    /// Says it ran the work and did not.
    Skips,
    /// Another app changes the sign-in before the work starts.
    ChangesTo(Option<&'static str>),
}

impl TestStore {
    pub fn holding(session: Option<&str>) -> Self {
        Self { held: Mutex::new(session.map(sign_in_of)), ..Self::default() }
    }

    pub fn reads(self, refused: &[bool]) -> Self {
        *self.reads.lock().unwrap() = refused.iter().rev().copied().collect();
        self
    }

    pub fn writes(self, refused: &[bool]) -> Self {
        *self.writes.lock().unwrap() = refused.iter().rev().copied().collect();
        self
    }

    /// Sets the answers to the calls from now on.
    pub fn answer_next(&self, reads: &[bool], writes: &[bool]) {
        *self.reads.lock().unwrap() = reads.iter().rev().copied().collect();
        *self.writes.lock().unwrap() = writes.iter().rev().copied().collect();
    }

    /// How many answers for writes were not used.
    pub fn writes_left(&self) -> usize {
        self.writes.lock().unwrap().len()
    }

    /// The session it holds, past every fault.
    pub fn held(&self) -> Option<String> {
        self.held.lock().unwrap().as_ref().map(|saved| saved.session.expose().to_owned())
    }

    /// What another app does: it saves its own sign-in under the lock.
    pub fn save_from_another_app(&self, session: &str) {
        let mut saved = Ok(());
        self.exclusive(&mut || saved = self.set(&sign_in_of(session))).unwrap();
        saved.unwrap();
    }

    /// Refuses with a message that repeats what the store holds.
    fn next(&self, answers: &Mutex<Vec<bool>>) -> Result<(), Error> {
        if answers.lock().unwrap().pop() == Some(true) { Err(self.refusal()) } else { Ok(()) }
    }

    fn refusal(&self) -> Error {
        Error::new(ErrorKind::Storage, format!("refused near {:?}", self.held()))
    }

    fn write(&self, value: Option<SavedSignIn>) -> Result<(), Error> {
        assert!(self.changing.load(Ordering::SeqCst), "a change outside `exclusive`");
        self.next(&self.writes)?;
        *self.held.lock().unwrap() = value;
        Ok(())
    }
}

impl SignInStore for TestStore {
    fn get(&self) -> Result<Option<SavedSignIn>, Error> {
        self.next(&self.reads)?;
        Ok(self.shadow.map(sign_in_of).or_else(|| self.held.lock().unwrap().clone()))
    }

    fn set(&self, saved: &SavedSignIn) -> Result<(), Error> {
        if self.loses_next.swap(false, Ordering::SeqCst) {
            self.write(None)?;
            return Err(Error::new(ErrorKind::Storage, "the value was lost"));
        }
        self.write(Some(self.other_app.map_or_else(|| saved.clone(), sign_in_of)))
    }

    fn delete(&self) -> Result<(), Error> {
        self.write(None)
    }

    fn exclusive(&self, work: &mut dyn FnMut()) -> Result<(), Error> {
        match self.lock {
            Lock::Refuses => return Err(self.refusal()),
            Lock::Skips => return Ok(()),
            Lock::ChangesTo(session) => *self.held.lock().unwrap() = session.map(sign_in_of),
            Lock::Works => {}
        }
        assert!(!self.changing.swap(true, Ordering::SeqCst), "one change at a time");
        work();
        self.changing.store(false, Ordering::SeqCst);
        Ok(())
    }
}

/// A store that keeps nothing and repeats what it was given.
pub struct RefusingStore;

impl SignInStore for RefusingStore {
    fn get(&self) -> Result<Option<SavedSignIn>, Error> {
        Ok(None)
    }

    fn set(&self, saved: &SavedSignIn) -> Result<(), Error> {
        Err(Error::new(ErrorKind::Storage, format!("could not store {}", saved.session.expose())))
    }

    fn delete(&self) -> Result<(), Error> {
        Ok(())
    }

    fn exclusive(&self, work: &mut dyn FnMut()) -> Result<(), Error> {
        work();
        Ok(())
    }
}

/// Two stores used as one: reads the first that holds a sign-in, saves in the first that accepts and
/// removes from both.
pub struct TwoStores(pub Arc<TestStore>, pub Arc<TestStore>);

impl SignInStore for TwoStores {
    fn get(&self) -> Result<Option<SavedSignIn>, Error> {
        Ok(self.0.get()?.or(self.1.get()?))
    }

    fn set(&self, saved: &SavedSignIn) -> Result<(), Error> {
        self.0.set(saved).or_else(|_| self.1.set(saved))
    }

    fn delete(&self) -> Result<(), Error> {
        self.0.delete().and(self.1.delete())
    }

    fn exclusive(&self, work: &mut dyn FnMut()) -> Result<(), Error> {
        let mut inner = Ok(());
        self.0.exclusive(&mut || inner = self.1.exclusive(work))?;
        inner
    }
}

/// A store another app also saves in. That app has its sign-in ready and waits for the lock, so it
/// saves as soon as the first change ends. A change outside the lock fails in [`TestStore`].
pub struct RacedStore {
    store: TestStore,
    newer: &'static str,
    waiting: AtomicBool,
}

impl RacedStore {
    /// The first save cannot be read back, so it is undone.
    pub fn holding(earlier: Option<&str>, newer: &'static str) -> Self {
        Self { store: TestStore::holding(earlier).reads(&[false, true]), newer, waiting: AtomicBool::new(true) }
    }

    pub fn held(&self) -> Option<String> {
        self.store.held()
    }
}

impl SignInStore for RacedStore {
    fn get(&self) -> Result<Option<SavedSignIn>, Error> {
        self.store.get()
    }

    fn set(&self, saved: &SavedSignIn) -> Result<(), Error> {
        self.store.set(saved)
    }

    fn delete(&self) -> Result<(), Error> {
        self.store.delete()
    }

    fn exclusive(&self, work: &mut dyn FnMut()) -> Result<(), Error> {
        self.store.exclusive(work)?;
        if self.waiting.swap(false, Ordering::SeqCst) {
            self.store.save_from_another_app(self.newer);
        }
        Ok(())
    }
}
