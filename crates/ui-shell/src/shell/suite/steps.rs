//! What [`SuiteFollow::run`](super::SuiteFollow::run) starts and the follow's frame carries through: the theme picker,
//! installs of picked and dropped theme files, the questions after them, and theme removal.

use crate::contract::OsFile;
use crate::dialog::{DialogId, PromptAnswer, PromptChoice, StandardPrompt};
use crate::runtime::env::{Label, WindowKey};
use crate::runtime::words::CommonWords;
use crate::shell::WindowDialogs;
use crate::shell::words::ShellWords;
use craft_host::{Host, PickId, PickRequest, Picked};
use craft_i18n::Words as Catalog;
use craft_theme::format::{self, THEME_EXTENSION};
use craft_theme::{AppId, IconPackId, ModeChoice, ThemeId, suite_app_name};
use craft_theme_store::{AppearanceDraft, Op, OpOutput, Scope, SelectionChange, StoreError, SuiteClient, Target};
use egui::Context;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;

/// A theme file on its way into the library.
#[derive(Clone, Debug)]
pub(super) struct ThemeFile {
    /// The file's name, for the questions.
    name: String,
    source: Source,
}

#[derive(Clone, Debug)]
enum Source {
    Path(PathBuf),
    Bytes(Arc<[u8]>),
}

impl ThemeFile {
    /// A file the OS dropped: its path, or its bytes where the platform gives no path. A web file held by reference
    /// has neither and is skipped.
    pub(super) fn dropped(file: OsFile) -> Option<Self> {
        let source = match (file.bytes, file.path) {
            (Some(bytes), _) => Source::Bytes(bytes),
            (None, Some(path)) => Source::Path(path),
            (None, None) => return None,
        };
        Some(ThemeFile { name: file.name, source })
    }

    fn read(&self, host: Option<&Host>) -> Result<Arc<[u8]>, String> {
        match &self.source {
            Source::Bytes(bytes) => Ok(Arc::clone(bytes)),
            // An app without a host has no file service to read through.
            Source::Path(path) => match host {
                Some(host) => host.files().read(path).map(Arc::from).map_err(|error| error.to_string()),
                None => Err("no file service".to_owned()),
            },
        }
    }
}

/// What an open question asks; its answer acts on it.
enum Question {
    /// The theme was installed: use it in this app or every app, or not now.
    Use(ThemeId),
    /// Another theme holds the file's id: install it as a copy.
    KeepBoth { file: ThemeFile, bytes: Arc<[u8]> },
    /// Remove the theme from the library.
    Remove(ThemeId),
    /// A notice with one answer.
    Notice,
}

/// An install the store is answering.
struct Installing {
    request: u64,
    file: ThemeFile,
    bytes: Arc<[u8]>,
}

/// The follow's import and removal steps.
#[derive(Default)]
pub(super) struct Steps {
    /// Import was asked for: the picker opens in the next frame.
    pick: bool,
    picking: Option<PickId>,
    /// Picked and dropped files not sent yet, in order.
    files: VecDeque<ThemeFile>,
    installing: Option<Installing>,
    /// Removal was asked for: the question opens in the next frame.
    remove: Option<ThemeId>,
    removing: Option<(u64, ThemeId)>,
    /// Questions to open on the main window's dialog host.
    asked: Vec<(StandardPrompt, Question)>,
    open: Vec<(DialogId, Question)>,
    /// A theme installed while a draft was previewed, for the host to put in its draft.
    pub(super) imported: Option<ThemeId>,
}

/// What a frame's steps need of the follow.
pub(super) struct StepCx<'a> {
    pub client: &'a mut SuiteClient,
    pub app: &'a AppId,
    /// The previewed draft: an install lands in it, and a theme it picks is in use.
    pub draft: Option<&'a AppearanceDraft>,
    pub host: Option<&'a Host>,
}

impl Steps {
    pub(super) fn import(&mut self) {
        self.pick = true;
    }

    pub(super) fn remove(&mut self, id: ThemeId) {
        self.remove = Some(id);
    }

    pub(super) fn dropped(&mut self, file: ThemeFile) {
        self.files.push_back(file);
    }

    /// True from an Import until its theme is installed, or its picker was cancelled.
    pub(super) fn importing(&self) -> bool {
        self.pick || self.picking.is_some() || !self.files.is_empty() || self.installing.is_some()
    }

    /// Whether anything is under way: the frame runs the steps only then.
    pub(super) fn busy(&self) -> bool {
        self.importing() || self.remove.is_some() || self.removing.is_some() || !self.asked.is_empty() || !self.open.is_empty()
    }

    /// Carries every step on as far as the answers that arrived allow. Returns whether the selection may have
    /// changed (an answer committed a choice).
    pub(super) fn run(&mut self, ctx: &Context, cx: StepCx<'_>) -> bool {
        let StepCx { client, app, draft, host } = cx;
        let all = host.map_or_else(Catalog::english, Host::words);
        let words = Words { shell: all.set::<ShellWords>(), common: all.set::<CommonWords>() };
        self.pick_files(host);
        self.install(client, host, &words);
        self.installed(client, app, draft, &words);
        if let Some(id) = self.remove.take() {
            self.ask_remove(client, draft, id, &words);
        }
        self.removed(client, draft, &words);
        self.questions(ctx, client, app)
    }

    fn pick_files(&mut self, host: Option<&Host>) {
        let Some(files) = host.map(Host::files) else {
            self.pick = false;
            return;
        };
        if std::mem::take(&mut self.pick) && self.picking.is_none() && files.can_pick() {
            self.picking = Some(files.pick(PickRequest::open("theme").filter("Theme", &[THEME_EXTENSION])));
        }
        let Some(answer) = self.picking.and_then(|id| files.take_answer(id)) else { return };
        self.picking = None;
        match answer {
            Picked::Paths(paths) => self.files.extend(paths.into_iter().map(|path| ThemeFile {
                name: path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default(),
                source: Source::Path(path),
            })),
            Picked::Contents(contents) => {
                self.files.extend(contents.into_iter().map(|(name, bytes)| ThemeFile { name, source: Source::Bytes(bytes.into()) }))
            }
            _ => {}
        }
    }

    /// Sends the next file waiting, one install at a time.
    fn install(&mut self, client: &mut SuiteClient, host: Option<&Host>, words: &Words) {
        while self.installing.is_none()
            && let Some(file) = self.files.pop_front()
        {
            match file.read(host) {
                Ok(bytes) => self.send(client, file, bytes, false),
                Err(error) => self.notice(words, &words.shell.theme_failed.fill(&[("name", &file.name), ("error", &error)])),
            }
        }
    }

    /// Sends `bytes` to the library, shown in the apps. An exported built-in carries a reserved id, so it joins as a
    /// copy under a new id, as ThemeCraft adds one.
    fn send(&mut self, client: &mut SuiteClient, file: ThemeFile, bytes: Arc<[u8]>, mut as_copy: bool) {
        let bytes = match format::builtin_copy(&bytes) {
            Some(Some(theme)) => match format::to_file(&theme).and_then(|file| format::write(&file)) {
                Ok(text) => Arc::from(text.into_bytes()),
                Err(_) => bytes,
            },
            _ => bytes,
        };
        if format::builtin_copy(&bytes).is_some() {
            as_copy = true;
        }
        let request = client.watch().request(Op::Import { bytes: Arc::clone(&bytes), as_copy, show_in_apps: true });
        self.installing = Some(Installing { request, file, bytes });
    }

    /// Takes the store's answer to the install: the theme goes into the previewed draft, or the installed question
    /// asks where to use it.
    fn installed(&mut self, client: &SuiteClient, app: &AppId, draft: Option<&AppearanceDraft>, words: &Words) {
        let Some(installing) = &self.installing else { return };
        let Some(result) = client.snapshot().result(installing.request).cloned() else { return };
        let Some(Installing { file, bytes, .. }) = self.installing.take() else { return };
        match result {
            Ok(OpOutput::Imported { id, already, missing_pack }) => {
                if draft.is_some() {
                    self.imported = Some(id);
                } else {
                    self.ask_use(client, app, id, already, missing_pack, &words.shell);
                }
            }
            Ok(_) => {}
            Err(StoreError::IdExists(_)) => {
                let name = theme_name(&bytes).unwrap_or_else(|| file.name.clone());
                let prompt = StandardPrompt::custom(words.shell.theme_id_taken.fill(&[("name", &name)]))
                    .title(words.shell.theme_not_installed.clone())
                    .button(PromptChoice::Proceed, words.shell.keep_both.clone())
                    .button(PromptChoice::Cancel, words.common.cancel.clone());
                self.asked.push((prompt, Question::KeepBoth { file, bytes }));
            }
            Err(StoreError::Format(errors)) => {
                let error = errors.0.first().map(ToString::to_string).unwrap_or_default();
                self.notice(words, &words.shell.not_a_theme.fill(&[("file", &file.name), ("error", &error)]));
            }
            Err(error) => self.notice(words, &words.shell.theme_failed.fill(&[("name", &file.name), ("error", &error.to_string())])),
        }
    }

    fn ask_use(&mut self, client: &SuiteClient, app: &AppId, id: ThemeId, already: bool, missing_pack: Option<IconPackId>, words: &ShellWords) {
        let name = client.preview(&id).map_or_else(|| id.as_str().to_owned(), |theme| theme.name);
        let message = if already { &words.theme_already } else { &words.theme_available };
        let app = suite_app_name(app).map_or_else(|| app.as_str().to_owned(), str::to_owned);
        let mut prompt = StandardPrompt::custom(message.fill(&[("name", &name)]))
            .title(words.theme_installed.clone())
            .button(PromptChoice::Proceed, Label::from(words.use_in_app.fill(&[("app", &app)])))
            .button(PromptChoice::Alternate, words.use_in_all_apps.clone())
            .button(PromptChoice::Cancel, words.not_now.clone());
        if let Some(pack) = missing_pack {
            prompt = prompt.paragraph(words.theme_missing_pack.fill(&[("pack", pack.as_str())]));
        }
        self.asked.push((prompt, Question::Use(id)));
    }

    fn ask_remove(&mut self, client: &SuiteClient, draft: Option<&AppearanceDraft>, id: ThemeId, words: &Words) {
        let name = client.preview(&id).map_or_else(|| id.as_str().to_owned(), |theme| theme.name);
        if let Some(users) = users_of(client, draft, &id, &words.shell) {
            self.refuse(words, &name, &users);
            return;
        }
        let prompt = StandardPrompt::custom(words.shell.remove_everywhere.clone())
            .title(Label::from(words.shell.remove_theme.fill(&[("name", &name)])))
            .button(PromptChoice::Proceed, words.shell.remove.clone())
            .button(PromptChoice::Cancel, words.common.cancel.clone());
        self.asked.push((prompt, Question::Remove(id)));
    }

    /// Takes the store's answer to a removal: a refusal (another app took the theme meanwhile) names the users.
    fn removed(&mut self, client: &SuiteClient, draft: Option<&AppearanceDraft>, words: &Words) {
        let Some((request, _)) = &self.removing else { return };
        let Some(result) = client.snapshot().result(*request).cloned() else { return };
        let Some((_, id)) = self.removing.take() else { return };
        let name = client.preview(&id).map_or_else(|| id.as_str().to_owned(), |theme| theme.name);
        match result {
            Ok(_) => {}
            Err(StoreError::InUse(_)) => {
                let users = users_of(client, draft, &id, &words.shell).unwrap_or_default();
                self.refuse(words, &name, &users);
            }
            Err(error) => self.notice(words, &words.shell.theme_failed.fill(&[("name", &name), ("error", &error.to_string())])),
        }
    }

    fn refuse(&mut self, words: &Words, name: &str, users: &str) {
        let prompt = StandardPrompt::custom(words.shell.theme_in_use.fill(&[("users", users)]))
            .title(Label::from(words.shell.theme_not_removed.fill(&[("name", name)])))
            .button(PromptChoice::Proceed, words.common.ok.clone());
        self.asked.push((prompt, Question::Notice));
    }

    fn notice(&mut self, words: &Words, message: &str) {
        let prompt = StandardPrompt::custom(message.to_owned())
            .title(words.shell.theme_not_installed.clone())
            .button(PromptChoice::Proceed, words.common.ok.clone());
        self.asked.push((prompt, Question::Notice));
    }

    /// Opens the questions asked and acts on the answers given. Returns whether an answer committed a choice.
    fn questions(&mut self, ctx: &Context, client: &mut SuiteClient, app: &AppId) -> bool {
        let dialogs = WindowDialogs::of(ctx, &WindowKey::main());
        let asked = std::mem::take(&mut self.asked);
        let mut answers = Vec::new();
        dialogs.with(|host| {
            for (prompt, question) in asked {
                let id = host.open(prompt.instance("suite-theme"));
                self.open.push((id, question));
            }
            let mut index = 0;
            while index < self.open.len() {
                match host.take_by_id::<StandardPrompt>(self.open[index].0) {
                    Some(answer) => answers.push((self.open.remove(index).1, answer)),
                    None => index += 1,
                }
            }
        });
        let mut committed = false;
        for (question, answer) in answers {
            let choice = answer.ok().map_or(PromptChoice::Cancel, |answer: PromptAnswer| answer.choice);
            match (question, choice) {
                (Question::Use(id), PromptChoice::Proceed | PromptChoice::Alternate) => {
                    let target = if choice == PromptChoice::Alternate { Target::AllApps } else { Target::ThisApp };
                    let view = client.app_view(app);
                    let edited = if target == Target::AllApps { view.suite } else { view.shown };
                    let mode = edited.mode.unwrap_or(ModeChoice::System);
                    let change = client.preview(&id).map_or_else(
                        || SelectionChange::use_modes(id.clone(), true, true),
                        |theme| SelectionChange::pick_theme(&theme).showing(mode),
                    );
                    client.commit(app, AppearanceDraft { target, same_as_all_apps: false, change });
                    committed = true;
                }
                (Question::KeepBoth { file, bytes }, PromptChoice::Proceed) => {
                    self.send(client, file, bytes, true);
                }
                (Question::Remove(id), PromptChoice::Proceed) => {
                    let request = client.watch().request(Op::Delete(id.clone()));
                    self.removing = Some((request, id));
                }
                _ => {}
            }
        }
        committed
    }
}

/// Who uses `id`, named for the refusal: the suite, the apps whose own choice picks it, and the previewed draft.
/// `None` when nobody does.
fn users_of(client: &SuiteClient, draft: Option<&AppearanceDraft>, id: &ThemeId, words: &ShellWords) -> Option<String> {
    let mut names: Vec<String> = client
        .accepted()
        .users(id)
        .into_iter()
        .map(|scope| match scope {
            Scope::Suite => words.all_apps.as_str().to_owned(),
            Scope::App(app) => suite_app_name(&app).map_or_else(|| app.as_str().to_owned(), str::to_owned),
        })
        .collect();
    let picks = |draft: &AppearanceDraft| [&draft.change.theme_light, &draft.change.theme_dark].into_iter().any(|slot| slot.as_ref() == Some(id));
    if draft.is_some_and(picks) {
        names.push(words.these_settings.as_str().to_owned());
    }
    let last = names.pop()?;
    Some(match names.is_empty() {
        true => last,
        false => words.users_and.fill(&[("list", &names.join(", ")), ("last", &last)]),
    })
}

/// The name in a theme file, when it parses.
fn theme_name(bytes: &[u8]) -> Option<String> {
    format::parse_shared(bytes).ok().map(|file| file.theme.name)
}

/// The word sets the questions use, in the host's language.
struct Words {
    shell: Arc<ShellWords>,
    common: Arc<CommonWords>,
}
