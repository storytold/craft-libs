#![doc = include_str!("../README.md")]
#![warn(missing_docs)]

mod files;
pub mod queue;
#[cfg(test)]
mod queue_tests;
mod services;
pub mod target;
pub mod time;

use std::sync::Arc;

use craft_i18n::{I18n, Lang, Words};

pub use files::{
    FileError, FileFilter, FileHandle, Files, NoPickFiles, PendingPick, PickAction, PickAnswer, PickId, PickKind, PickRequest, Picked, PickedAction,
    ScriptedFiles, WriteIntent,
};
#[cfg(not(target_arch = "wasm32"))]
pub use services::ThreadJobs;
pub use services::{AppIconSource, AppInfo, Commands, InlineJobs, Jobs, ManualJobs, MemorySections, NoCommands, Section, SectionStore, Wake};
#[cfg(feature = "ui")]
pub use ui::HostScope;

/// The app's shared services, built once at startup and installed on the egui context.
/// Every library feature reads them with `Host::of(ui)`; none takes them as parameters.
#[derive(Clone)]
pub struct Host {
    app: AppInfo,
    app_icon: Option<AppIconSource>,
    i18n: Option<Arc<I18n>>,
    lang: Lang,
    settings: Arc<dyn SectionStore>,
    commands: Arc<dyn Commands>,
    jobs: Arc<dyn Jobs>,
    files: Arc<dyn Files>,
    /// Unique per host built (`generation`).
    generation: u64,
}

/// A generation no host built before has.
fn next_generation() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Collects a [`Host`]'s services; each one defaults when not set.
pub struct HostBuilder {
    app: AppInfo,
    app_icon: Option<AppIconSource>,
    i18n: Option<Arc<I18n>>,
    lang: Option<Lang>,
    settings: Option<Arc<dyn SectionStore>>,
    commands: Option<Arc<dyn Commands>>,
    jobs: Option<Arc<dyn Jobs>>,
    files: Option<Arc<dyn Files>>,
}

impl Host {
    /// Starts a host for `app`; every service not set on the builder gets its default.
    pub fn builder(app: AppInfo) -> HostBuilder {
        HostBuilder { app, app_icon: None, i18n: None, lang: None, settings: None, commands: None, jobs: None, files: None }
    }

    /// Which host this is: a host and its clones hold the same services and language, and one built anew
    /// ([`HostBuilder::build`], [`Host::with_lang`], [`Host::with_files`]) gets a new generation. What the services
    /// hold (settings sections, catalogs) changes inside them without changing the generation.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The app's name and version.
    pub fn app(&self) -> &AppInfo {
        &self.app
    }

    /// The app's shipped icon ([`HostBuilder::app_icon`]); `None` when the app gave none.
    pub fn app_icon(&self) -> Option<&AppIconSource> {
        self.app_icon.as_ref()
    }

    /// The app's catalogs; `None` until the app uses craft-i18n (library words are English then).
    pub fn i18n(&self) -> Option<&I18n> {
        self.i18n.as_deref()
    }

    /// [`Host::i18n`] as the shared handle, for code that keeps the catalogs (craft-ui's `Words`).
    pub fn i18n_shared(&self) -> Option<&Arc<I18n>> {
        self.i18n.as_ref()
    }

    /// The interface language.
    pub fn lang(&self) -> Lang {
        self.lang
    }

    /// The catalogs' words in the interface language, English without catalogs: the words craft-ui's env shows, for
    /// code that runs without a `Ui` (a command, a file export).
    pub fn words(&self) -> Words {
        match &self.i18n {
            Some(i18n) => Words::from_i18n(Arc::clone(i18n), self.lang),
            None => Words::english(),
        }
    }

    /// The interface language's code, lowercase BCP 47 (`"en"` without catalogs): what picks its text folding and sort
    /// order.
    pub fn language_code(&self) -> &str {
        self.i18n.as_ref().map_or("en", |i18n| i18n.code(self.lang))
    }

    /// The store of library features' settings sections.
    pub fn settings(&self) -> &dyn SectionStore {
        &*self.settings
    }

    /// Command labels and hints by command id.
    pub fn commands(&self) -> &dyn Commands {
        &*self.commands
    }

    /// The file service: pickers, reads and writes (`craft_dialogs::FileService` on native).
    pub fn files(&self) -> &dyn Files {
        &*self.files
    }

    /// The background job service.
    pub fn jobs(&self) -> &dyn Jobs {
        &*self.jobs
    }

    /// [`Host::jobs`] as the shared handle, for code that keeps it (a
    /// [`JobQueue`](queue::JobQueue) spawns its lanes on it).
    pub fn jobs_shared(&self) -> &Arc<dyn Jobs> {
        &self.jobs
    }

    /// A copy in another language; install it to switch the interface.
    pub fn with_lang(&self, lang: Lang) -> Host {
        Host { lang, generation: next_generation(), ..self.clone() }
    }

    /// A copy with another file service; install it to switch the pickers.
    pub fn with_files(&self, files: Arc<dyn Files>) -> Host {
        Host { files, generation: next_generation(), ..self.clone() }
    }

    /// The stored value of section `S`, or `S::default()` when it is missing or does not fit `S`.
    pub fn setting<S: Section>(&self) -> S {
        self.settings.read(S::KEY).and_then(|table| table.try_into().ok()).unwrap_or_default()
    }

    /// Stores `value` as section `S`.
    pub fn set_setting<S: Section>(&self, value: &S) {
        if let Ok(table) = toml::Table::try_from(value) {
            self.settings.write(S::KEY, table);
        }
    }
}

impl HostBuilder {
    /// The app's shipped icon: its window icon on Windows and Linux, and what the suite's places that show the app
    /// draw (`AppIcon`, the update dialogs), unless the followed theme names an app-icon set with an entry for
    /// [`AppInfo::id`]. Default: none; the window then has no icon and those dialogs show the name's first letter.
    pub fn app_icon(mut self, icon: AppIconSource) -> Self {
        self.app_icon = Some(icon);
        self
    }

    /// Default: none (English).
    pub fn i18n(mut self, i18n: Arc<I18n>) -> Self {
        self.i18n = Some(i18n);
        self
    }

    /// Default: the catalogs' system language, else English.
    pub fn lang(mut self, lang: Lang) -> Self {
        self.lang = Some(lang);
        self
    }

    /// Default: [`MemorySections`].
    pub fn settings(mut self, settings: Arc<dyn SectionStore>) -> Self {
        self.settings = Some(settings);
        self
    }

    /// Default: [`NoCommands`] (English labels).
    pub fn commands(mut self, commands: Arc<dyn Commands>) -> Self {
        self.commands = Some(commands);
        self
    }

    /// Default: `ThreadJobs`; [`InlineJobs`] on wasm32.
    pub fn jobs(mut self, jobs: Arc<dyn Jobs>) -> Self {
        self.jobs = Some(jobs);
        self
    }

    /// Default: [`NoPickFiles`] (every picker answers Cancelled; plain file system reads and writes).
    pub fn files(mut self, files: Arc<dyn Files>) -> Self {
        self.files = Some(files);
        self
    }

    /// Builds the host, filling every unset service with its default.
    pub fn build(self) -> Host {
        let lang = self.lang.or_else(|| self.i18n.as_ref().map(|i18n| i18n.system_lang())).unwrap_or(Lang::EN);
        Host {
            app: self.app,
            app_icon: self.app_icon,
            i18n: self.i18n,
            lang,
            settings: self.settings.unwrap_or_else(|| Arc::new(MemorySections::default())),
            commands: self.commands.unwrap_or_else(|| Arc::new(NoCommands)),
            jobs: self.jobs.unwrap_or_else(default_jobs),
            files: self.files.unwrap_or_else(|| Arc::new(NoPickFiles::default())),
            generation: next_generation(),
        }
    }

    /// `build().install(ctx)`.
    #[cfg(feature = "ui")]
    pub fn install(self, ctx: &egui::Context) {
        self.build().install(ctx);
    }
}

/// The jobs a host runs when its builder sets none, and what a library feature runs its background work on when no
/// host is installed: [`ThreadJobs`] on native targets. On wasm32 it is [`InlineJobs`]; a [`queue::JobQueue`] there
/// has no lanes (`QueueOptions::default_lanes` is 0), so its owner runs one job per pass with `run_inline` and no
/// job runs inside the call that queued it.
#[cfg(not(target_arch = "wasm32"))]
pub fn default_jobs() -> Arc<dyn Jobs> {
    Arc::new(ThreadJobs)
}

/// The jobs a host runs when its builder sets none; see the native definition.
#[cfg(target_arch = "wasm32")]
pub fn default_jobs() -> Arc<dyn Jobs> {
    Arc::new(InlineJobs)
}

#[cfg(feature = "ui")]
mod ui {
    use std::sync::Arc;

    use egui::{Context, Plugin, Ui};

    use super::Host;

    /// The installed host, kept as a plugin so that a reset of the context's memory does not drop it.
    #[derive(Default)]
    struct Installed(Option<Arc<Host>>);

    impl Plugin for Installed {
        fn debug_name(&self) -> &'static str {
            "craft_host::Host"
        }
    }

    /// Puts the host that was installed before back when it drops; see [`Host::install_scoped`].
    #[must_use = "the host stays installed only while the scope is held"]
    pub struct HostScope {
        ctx: Context,
        before: Option<Arc<Host>>,
    }

    impl Drop for HostScope {
        fn drop(&mut self) {
            self.ctx.plugin_or_default::<Installed>().lock().0 = self.before.take();
        }
    }

    impl Host {
        /// Stores the host in a context plugin, so a memory reset leaves it installed.
        pub fn install(self, ctx: &Context) {
            ctx.plugin_or_default::<Installed>().lock().0 = Some(Arc::new(self));
        }

        /// Installs the host until the returned scope drops, then puts back the host that was
        /// installed before (or none). A story swaps a service this way for the time it draws, so
        /// the next story sees the app's own host again.
        pub fn install_scoped(self, ctx: &Context) -> HostScope {
            let before = ctx.plugin_or_default::<Installed>().lock().0.replace(Arc::new(self));
            HostScope { ctx: ctx.clone(), before }
        }

        /// The installed host, or `None`. Library words and numbers use this and fall back to
        /// English, so tests, stories and apps without a Host keep working.
        pub fn try_of(ui: &Ui) -> Option<Arc<Host>> {
            Host::try_of_ctx(ui.ctx())
        }

        /// [`Host::try_of`] from an egui context.
        pub fn try_of_ctx(ctx: &Context) -> Option<Arc<Host>> {
            ctx.plugin_opt::<Installed>().and_then(|installed| installed.lock().0.clone())
        }

        /// The installed host. Panics with "Host::install was not called"; only for features that
        /// cannot work without a service.
        #[allow(clippy::panic, reason = "a missing Host is a programming error of the app")]
        pub fn of(ui: &Ui) -> Arc<Host> {
            Host::try_of(ui).expect("Host::install was not called")
        }
    }
}

#[cfg(test)]
mod tests {

    use super::*;

    #[cfg(feature = "ui")]
    const APP: AppInfo = AppInfo { id: "test", name: "Test", version: "1.0" };

    #[test]
    fn scripted_non_save_picks_return_the_path_from_a_save_answer() {
        let files = ScriptedFiles::held();
        let path = std::path::PathBuf::from("/docs/chosen");
        for request in [PickRequest::open("import"), PickRequest::open_many("import"), PickRequest::folder("import")] {
            let id = files.pick(request);
            assert_eq!(files.answer_next(Picked::Saved { path: path.clone(), file_type: Some(0) }), Ok(()));
            assert_eq!(files.take_answer(id), Some(Picked::Paths(vec![path.clone()])));
        }
        assert!(files.written().is_empty(), "non-save picks write nothing");
        assert!(files.file(&path).is_none());
    }

    /// A scripted press reports only what a picker can: a press that names no button of the pick is refused and leaves
    /// the pick open, so an app test cannot pass on a press no user could make.
    #[test]
    fn a_scripted_press_names_one_of_the_picks_actions() {
        let files = ScriptedFiles::held();
        let id = files.pick(PickRequest::save("document").action(PickAction::new("Save a Copy")));
        assert_eq!(files.press_action(PickedAction::new(1, "art", None)), None, "the pick has one action");
        assert_eq!((files.open(), files.take_answer(id)), (1, None), "the pick is still open");
        assert_eq!(files.press_action(PickedAction::new(0, "art", None)), Some(id));
        assert_eq!(files.take_answer(id), Some(Picked::Cancelled));
        assert_eq!(files.take_action(id).map(|pressed| pressed.index), Some(0));
    }

    /// A note with no text is no reason to leave the system's dialog: only buttons, a note with text or `fallback` ask for
    /// the in-app chooser.
    #[test]
    fn a_request_with_a_blank_note_and_no_buttons_keeps_the_system_dialog() {
        assert!(!PickRequest::open("import").wants_chooser());
        assert!(!PickRequest::open("import").info("").wants_chooser());
        assert!(!PickRequest::open("import").info("  ").wants_chooser());
        assert!(PickRequest::open("import").info("Note").wants_chooser());
        assert!(PickRequest::open("import").info("").action(PickAction::new("Copy")).wants_chooser());
        assert!(PickRequest::open("import").fallback(true).wants_chooser());
    }

    /// A write to a path set with `failing_writes` returns the refused-write error and keeps what the path held; every
    /// other path writes: a refusal that wrote anyway, or that refused every path, would test a failed save on the
    /// wrong path.
    #[test]
    fn failing_writes_refuse_only_their_path() {
        let files = ScriptedFiles::new().with_file("/docs/a.pdf", b"old".to_vec()).failing_writes("/docs/a.pdf");
        let refused = files.write(std::path::Path::new("/docs/a.pdf"), b"new", WriteIntent::Save);
        assert_eq!(refused, Err(FileError::PermissionDenied("/docs/a.pdf".into())));
        assert_eq!(files.file(std::path::Path::new("/docs/a.pdf")).as_deref(), Some(&b"old"[..]), "the refused write kept the old bytes");
        assert_eq!(files.write(std::path::Path::new("/docs/b.pdf"), b"new", WriteIntent::Save), Ok(false));
        assert_eq!(files.file(std::path::Path::new("/docs/b.pdf")).as_deref(), Some(&b"new"[..]));
    }

    /// A picker save to a path set with `failing_writes` answers the refused-write message and leaves the path as it was;
    /// a save elsewhere, and a pick that carries no bytes, still answer the chosen path.
    #[test]
    fn failing_writes_refuse_a_picker_save() {
        let refused = std::path::PathBuf::from("/docs/a.pdf");
        let saved = |path: &str| Picked::Saved { path: path.into(), file_type: None };
        let files = ScriptedFiles::answering([saved("/docs/a.pdf"), saved("/docs/b.pdf"), saved("/docs/a.pdf")])
            .with_file(&refused, b"old".to_vec())
            .failing_writes(&refused);

        let id = files.save(PickRequest::save("export"), b"new".to_vec());
        assert_eq!(files.take_answer(id), Some(Picked::Failed(FileError::PermissionDenied(refused.clone()).to_string())));
        assert_eq!(files.file(&refused).as_deref(), Some(&b"old"[..]), "the refused save kept the old bytes");
        assert!(files.written().is_empty(), "a refused save is not listed as a write");

        let id = files.save(PickRequest::save("export"), b"new".to_vec());
        assert_eq!(files.take_answer(id), Some(saved("/docs/b.pdf")));
        assert_eq!(files.file(std::path::Path::new("/docs/b.pdf")).as_deref(), Some(&b"new"[..]));

        let id = files.pick(PickRequest::save("export"));
        assert_eq!(files.take_answer(id), Some(saved("/docs/a.pdf")), "choosing a path writes nothing");
    }

    /// The written paths list each write that took, in order, and nothing else: a list that took in a refused write or a
    /// file the test put there would let "nothing was written outside the folder" fail, or pass, on the wrong paths.
    #[test]
    fn written_lists_the_writes_that_took_in_order() {
        let files = ScriptedFiles::new().with_file("/docs/kept.pdf", b"old".to_vec()).failing_writes("/docs/refused.pdf");
        for path in ["/out/b.pdf", "/docs/refused.pdf", "/out/a.pdf", "/out/b.pdf"] {
            let _ = files.write(std::path::Path::new(path), b"new", WriteIntent::Save);
        }
        let written: Vec<std::path::PathBuf> = ["/out/b.pdf", "/out/a.pdf", "/out/b.pdf"].map(Into::into).into();
        assert_eq!(files.written(), written);
    }

    /// `Files::exists` reports files already present or written through the service and ignores refused writes:
    /// batch writers rely on it to pick a fresh name instead of replacing an existing file.
    #[test]
    fn exists_reports_present_and_written_files() {
        let existing = std::path::Path::new("/batch/notes.pdf");
        let missing = std::path::Path::new("/batch/new.pdf");
        let refused = std::path::Path::new("/batch/refused.pdf");
        let files = ScriptedFiles::new().with_file(existing, b"keep".to_vec()).failing_writes(refused);
        assert!(files.exists(existing), "a pre-existing scripted file exists");
        assert!(!files.exists(missing), "a path not in the service does not exist");
        assert!(files.write(refused, b"no", WriteIntent::SaveAs).is_err());
        assert!(!files.exists(refused), "a refused write does not create an entry");
        assert_eq!(files.write(missing, b"ok", WriteIntent::SaveAs), Ok(false));
        assert!(files.exists(missing), "an accepted write exists afterwards");

        #[cfg(not(target_arch = "wasm32"))]
        {
            let scratch = craft_testkit::TempDir::new("craft-host-exists").unwrap();
            let dir = scratch.path();
            let on_disk = dir.join("present.pdf");
            let absent = dir.join("absent.pdf");
            let disk = NoPickFiles::default();
            assert!(!disk.exists(&on_disk));
            assert!(!disk.exists(&absent));
            assert_eq!(disk.write(&on_disk, b"data", WriteIntent::SaveAs), Ok(false));
            assert!(disk.exists(&on_disk), "NoPickFiles reports a written file on disk");
            assert!(!disk.exists(&absent), "NoPickFiles reports a missing path as absent");
        }
    }

    /// Uses at least `frames` times 64 KiB of stack and returns how many frames it went down.
    #[cfg(not(target_arch = "wasm32"))]
    fn use_stack(frames: usize) -> usize {
        let frame = std::hint::black_box([0u8; 64 << 10]);
        let below = if frames <= 1 { 0 } else { use_stack(frames - 1) };
        // Read after the call, so the frame stays on the stack while the ones below it run.
        std::hint::black_box(&frame);
        below + 1
    }

    /// A job of the default service finishes with twice the stack std gives a thread. Without room for it the process
    /// ends here, as an app would.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_default_job_has_room_for_a_deep_call_chain() {
        const FRAMES: usize = 64;
        let (done, result) = std::sync::mpsc::channel();
        let job = Box::new(move || {
            let _ = done.send((std::thread::current().name().map(str::to_owned), use_stack(FRAMES)));
        });
        Host::builder(APP).build().jobs().spawn("deep-job", job);
        // A job that was dropped or panicked closes the channel, so this does not wait for ever.
        assert_eq!(result.recv(), Ok((Some("deep-job".to_owned()), FRAMES)));
    }

    #[cfg(feature = "ui")]
    #[test]
    fn installed_host_survives_a_memory_reset() {
        let ctx = egui::Context::default();
        assert!(Host::try_of_ctx(&ctx).is_none());
        Host::builder(APP).lang(Lang::PSEUDO).install(&ctx);
        ctx.memory_mut(|m| *m = Default::default());
        assert_eq!(Host::try_of_ctx(&ctx).map(|h| h.lang()), Some(Lang::PSEUDO));
    }

    /// `Picked` keeps the variants apps match without a wildcard: a match over these compiles only while no other
    /// answer exists.
    #[test]
    fn a_pick_answer_matches_exhaustively_over_its_variants() {
        let named = |picked: &Picked| match picked {
            Picked::Cancelled => "cancelled",
            Picked::Paths(_) => "paths",
            Picked::Saved { .. } => "saved",
            Picked::Contents(_) => "contents",
            Picked::Unavailable(_) => "unavailable",
            Picked::Failed(_) => "failed",
            Picked::Downloaded(_) => "downloaded",
        };
        assert_eq!(named(&Picked::Contents(vec![("a.png".into(), Vec::new())])), "contents");
        assert_eq!(Picked::Contents(vec![("a.png".into(), Vec::new())]).paths(), [std::path::PathBuf::from("a.png")]);
    }

    /// A service that never answers by reference keeps `take_handles` at `None`, a by-reference request included: its
    /// answer comes from `take_answer` as any pick's does.
    #[test]
    fn a_service_without_handles_answers_a_by_reference_pick_in_take_answer() {
        let files = NoPickFiles::default();
        let id = files.pick(PickRequest::open("import").by_reference());
        assert_eq!(files.take_handles(id), None);
        assert_eq!(files.take_answer(id), Some(Picked::Cancelled));
    }

    /// A Save answer counts as one nobody was asked about when the test says so; a canceled one never does.
    #[test]
    fn a_scripted_save_can_be_one_nobody_was_asked_about() {
        let saved = Picked::Saved { path: "out.png".into(), file_type: None };
        for unasked in [false, true] {
            let files = ScriptedFiles::answering([saved.clone(), Picked::Cancelled, saved.clone()]);
            let files = if unasked { files.saving_unasked() } else { files };
            let (first, second) = (files.pick(PickRequest::save("export")), files.pick(PickRequest::save("export")));
            let written = files.save(PickRequest::save("export"), b"ours".to_vec());
            assert_eq!(files.take_answer_unasked(first), Some((saved.clone(), unasked)));
            assert_eq!(files.take_answer_unasked(second), Some((Picked::Cancelled, false)));
            assert_eq!(files.take_answer(first), None, "the answer was taken");
            assert_eq!(files.take_answer_unasked(written), Some((saved.clone(), false)), "the service wrote the file");
        }
    }
}
