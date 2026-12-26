//! The XDG Settings portal: reading colour scheme, contrast, motion, text scale, caret blink, button layout and icons,
//! and watching for changes.

use super::caret::from_gtk;
use super::desktop::{self, Schemas};
use super::files::{GtkCaretFiles, kde_factor_reduces, reduced_motion_from_files};
use super::{Contrast, Shared, Theme};
use futures_lite::{StreamExt, future::zip};
use std::{
    cell::Cell,
    path::{Path, PathBuf},
    pin::Pin,
    sync::Arc,
    time::Duration,
};
use zbus::zvariant::{OwnedValue, Value};
const DEST: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const IFACE: &str = "org.freedesktop.portal.Settings";
const STANDARD: &str = "org.freedesktop.appearance";
const GNOME: &str = "org.gnome.desktop.interface";
const KEY: &str = "color-scheme";
const WM: &str = "org.gnome.desktop.wm.preferences";
const LAYOUT_KEY: &str = "button-layout";
const ICONS_KEY: &str = "icon-theme";
const CONTRAST_KEY: &str = "contrast";
const MOTION_KEY: &str = "reduced-motion";
const ANIMATIONS_KEY: &str = "enable-animations";
const KDE: &str = "org.kde.kdeglobals.KDE";
const KDE_MOTION_KEY: &str = "AnimationDurationFactor";
// Read from the desktop's own schema only (`Shared::schemas`): elsewhere the schema's key holds its
// default or another session's value, not what this desktop applies to its own text.
const TEXT_SCALE_KEY: &str = "text-scaling-factor";
// The caret's keys, read from the desktop's own schema only (`caret_schema`), as `TEXT_SCALE_KEY` is.
const CARET_KEY: &str = "cursor-blink";
const CARET_TIME_KEY: &str = "cursor-blink-time";
/// The text scales applied; outside them a desktop's factor is no scaling, never clamped.
const TEXT_SCALES: std::ops::RangeInclusive<f64> = 0.5..=3.0;
// In tests a call stays unanswered until the pretend portal answers it, on a slow machine too.
const TIMEOUT: Duration = Duration::from_secs(if cfg!(test) { 600 } else { 2 });

// Outer None means unknown/malformed; Some(None) is an explicit no-preference answer.
// GNOME 42-46 writes 'default' (portal value 0) for Settings > Appearance > Light, so on GNOME
// both mean light; elsewhere both are no preference.
fn decode(namespace: &str, value: &Value<'_>, gnome: bool) -> Option<Option<Theme>> {
    match (namespace, value) {
        (STANDARD, Value::U32(n)) => Some(match n {
            1 => Some(Theme::Dark),
            2 => Some(Theme::Light),
            0 if gnome => Some(Theme::Light),
            _ => None,
        }),
        (GNOME, Value::Str(s)) => Some(match s.as_str() {
            "prefer-dark" => Some(Theme::Dark),
            "prefer-light" => Some(Theme::Light),
            "default" if gnome => Some(Theme::Light),
            _ => None,
        }),
        _ => None,
    }
}
// The legacy `Read` wraps the value in one more variant; anything else is malformed.
fn unwrap_legacy<'a>(value: &'a Value<'a>, legacy: bool) -> Option<&'a Value<'a>> {
    match (legacy, value) {
        (false, value) => Some(value),
        (true, Value::Value(inner)) => Some(inner),
        (true, _) => None,
    }
}
fn reply(namespace: &str, value: &Value<'_>, legacy: bool, gnome: bool) -> Option<Option<Theme>> {
    decode(namespace, unwrap_legacy(value, legacy)?, gnome)
}
// `None` means malformed. The portal spec treats unknown values as 0, no preference.
fn decode_contrast(namespace: &str, value: &Value<'_>) -> Option<Contrast> {
    match (namespace, value) {
        (STANDARD, Value::U32(n)) => Some(if *n == 1 { Contrast::High } else { Contrast::Standard }),
        _ => None,
    }
}
fn contrast_reply(value: &Value<'_>, legacy: bool) -> Option<Contrast> {
    decode_contrast(STANDARD, unwrap_legacy(value, legacy)?)
}
// Whether motion is reduced: the portal's `reduced-motion` (1 reduced; other values are no
// preference), GNOME's `enable-animations` boolean, inverted, or KDE's `AnimationDurationFactor`
// (0 makes every animation instant). `None` means malformed.
fn decode_motion(namespace: &str, value: &Value<'_>) -> Option<bool> {
    match (namespace, value) {
        (STANDARD, Value::U32(n)) => Some(*n == 1),
        (GNOME, Value::Bool(enabled)) => Some(!enabled),
        (KDE, Value::F64(factor)) => kde_factor_reduces(*factor),
        // KConfig hands an entry read without a type over as its text.
        (KDE, Value::Str(text)) => text.as_str().trim().parse::<f64>().ok().and_then(kde_factor_reduces),
        _ => None,
    }
}
fn motion_reply(namespace: &str, value: &Value<'_>, legacy: bool) -> Option<bool> {
    decode_motion(namespace, unwrap_legacy(value, legacy)?)
}
// `None` means malformed. Any string is an answer, the empty one included: what the buttons
// mean, and what an unusable layout falls back to, is craft-window's call.
fn decode_layout(value: &Value<'_>) -> Option<String> {
    let Value::Str(s) = value else { return None };
    Some(s.as_str().trim().to_string())
}
fn layout_reply(value: &Value<'_>, legacy: bool) -> Option<String> {
    decode_layout(unwrap_legacy(value, legacy)?)
}
// `None` means malformed. A blank name is no answer.
fn decode_icons(value: &Value<'_>) -> Option<String> {
    let Value::Str(s) = value else { return None };
    Some(s.as_str().trim().to_string()).filter(|name| !name.is_empty())
}
fn icons_reply(value: &Value<'_>, legacy: bool) -> Option<String> {
    decode_icons(unwrap_legacy(value, legacy)?)
}
// GNOME's `text-scaling-factor`, a double. Outer `None` means malformed; `Some(None)` is a
// factor that is not finite or outside `TEXT_SCALES`, which means no scaling.
fn decode_text_scale(value: &Value<'_>) -> Option<Option<f32>> {
    let Value::F64(factor) = value else { return None };
    Some((factor.is_finite() && TEXT_SCALES.contains(factor)).then_some(*factor as f32))
}
fn text_scale_reply(value: &Value<'_>, legacy: bool) -> Option<Option<f32>> {
    decode_text_scale(unwrap_legacy(value, legacy)?)
}
// `gsettings get` prints the double as text (`1.25`); text that isn't a number is malformed.
fn gsettings_text_scale(text: &str) -> Option<Option<f32>> {
    decode_text_scale(&Value::F64(text.trim().parse().ok()?))
}
/// GNOME's two caret keys, which Cinnamon's schema has too: whether it blinks, and the milliseconds of a whole blink.
/// `None` is no answer or a malformed one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Caret {
    blink: Option<bool>,
    cycle: Option<i32>,
}
impl Caret {
    /// Takes the value `key` changed to; a malformed one and other keys change nothing.
    fn apply(&mut self, key: &str, value: &Value<'_>) {
        match (key, value) {
            (CARET_KEY, Value::Bool(blink)) => self.blink = Some(*blink),
            (CARET_TIME_KEY, Value::I32(cycle)) => self.cycle = Some(*cycle),
            _ => {}
        }
    }
    /// What the portal answers for `key`, on its own.
    fn reply(key: &str, value: &Value<'_>, legacy: bool) -> Option<Caret> {
        let mut caret = Caret::default();
        caret.apply(key, unwrap_legacy(value, legacy)?);
        caret.answered().then_some(caret)
    }
    fn answered(self) -> bool {
        self != Caret::default()
    }
    /// Each key's value here, else in `other`.
    fn or(self, other: Caret) -> Caret {
        Caret { blink: self.blink.or(other.blink), cycle: self.cycle.or(other.cycle) }
    }
    /// The values here of the keys `other` has none for.
    fn missing_from(self, other: Caret) -> Caret {
        Caret { blink: self.blink.filter(|_| other.blink.is_none()), cycle: self.cycle.filter(|_| other.cycle.is_none()) }
    }
}
/// The current portal session's answers and the last known value of each caret key.
#[derive(Default)]
struct GnomeCaret {
    /// Whether the first portal attempt finished.
    asked: Cell<bool>,
    portal: Cell<Caret>,
    /// Whether a valid change was received in the current portal session.
    saw_change: Cell<bool>,
    /// Whether a first answer of the current session waits to be published with the other key's.
    waiting: Cell<bool>,
    known: Cell<Caret>,
    /// The ticks the known switch and time date from. A `gsettings` value dates from the start of its read.
    known_at: Cell<(u64, u64)>,
    clock: Cell<u64>,
}
impl GnomeCaret {
    /// The next tick, later than every one before it.
    fn tick(&self) -> u64 {
        let tick = self.clock.get().wrapping_add(1);
        self.clock.set(tick);
        tick
    }
    /// Takes each value of `caret`, which dates from `at`, unless a later one is known.
    fn learn(&self, caret: Caret, at: u64) {
        let (mut known, (mut blink_at, mut cycle_at)) = (self.known.get(), self.known_at.get());
        if caret.blink.is_some() && blink_at <= at {
            (known.blink, blink_at) = (caret.blink, at);
        }
        if caret.cycle.is_some() && cycle_at <= at {
            (known.cycle, cycle_at) = (caret.cycle, at);
        }
        self.known.set(known);
        self.known_at.set((blink_at, cycle_at));
    }
    /// Publishes the caret blink when at least one key has a known value.
    fn publish(&self, shared: &Shared) {
        let caret = self.known.get();
        if caret.answered() {
            shared.publish_caret(from_gtk(caret.blink, caret.cycle));
        }
    }
    /// Takes the portal's first answer for a key in a session, unless a change of that key came before it.
    fn first(&self, shared: &Shared, answer: Caret) {
        let portal = self.portal.get();
        let answer = answer.missing_from(portal);
        self.portal.set(answer.or(portal));
        self.learn(answer, self.tick());
        if self.saw_change.get() {
            self.publish(shared);
        } else {
            self.waiting.set(true);
        }
    }
    /// Takes the value the portal says `key` changed to. A malformed one changes and publishes nothing.
    fn changed(&self, shared: &Shared, key: &str, value: &Value<'_>) {
        let mut change = Caret::default();
        change.apply(key, value);
        if !change.answered() {
            return;
        }
        self.saw_change.set(true);
        self.waiting.set(false);
        self.portal.set(change.or(self.portal.get()));
        self.learn(change, self.tick());
        self.publish(shared);
    }
    /// Replaces the portal answers and fills in missing keys.
    async fn answered(&self, shared: &Shared, caret: Caret, gsettings: impl AsyncFn() -> Caret) {
        self.asked.set(true);
        self.waiting.set(false);
        self.portal.set(caret);
        self.learn(caret, self.tick());
        self.fill(shared, gsettings).await;
    }
    /// Clears session answers and reads the fallback if the first attempt ends without answers. A fallback read still
    /// running keeps counting, except for a key the session answered after that read began. A first answer that still
    /// waited for the other key's is published.
    async fn ended(&self, shared: &Shared, gsettings: impl AsyncFn() -> Caret) {
        self.portal.set(Caret::default());
        self.saw_change.set(false);
        let waited = self.waiting.replace(false);
        if !self.asked.replace(true) {
            self.fill(shared, gsettings).await;
        } else if waited {
            self.publish(shared);
        }
    }
    /// Reads the fallback for missing keys after the first portal attempt. While a first answer waits for the other
    /// key's, publishes only when that key cannot change the caret: both are known, or the caret is known to be steady.
    async fn fill(&self, shared: &Shared, gsettings: impl AsyncFn() -> Caret) {
        let portal = self.portal.get();
        if self.asked.get() && (portal.blink.is_none() || portal.cycle.is_none()) {
            let started = self.tick();
            let answer = gsettings().await;
            self.learn(answer.missing_from(self.portal.get()), started);
        }
        let known = self.known.get();
        if !self.waiting.get() || matches!((known.blink, known.cycle), (Some(false), _) | (Some(true), Some(_))) {
            self.publish(shared);
        }
    }
    /// `gsettings` sends no changes, so what it fills in is asked for again each time the app becomes active.
    async fn follow_activation(&self, shared: &Shared, gsettings: impl AsyncFn() -> Caret) {
        while shared.activated.1.recv().await.is_ok() {
            self.fill(shared, &gsettings).await;
        }
    }
}
/// The schema whose caret keys the desktop applies: Cinnamon's own, or GNOME's. `None` elsewhere, where GTK's settings
/// files answer.
fn caret_schema(shared: &Shared) -> Option<&'static str> {
    if shared.schemas == Schemas::Cinnamon { Some(desktop::CINNAMON_INTERFACE) } else { shared.gnome.then_some(GNOME) }
}
/// The caret keys of `schema` as `gsettings` has them, on the host from a Flatpak.
async fn gsettings_caret(schema: &'static str) -> Caret {
    let (path, sandboxed) = (std::env::var_os("PATH"), sandboxed());
    let get = async |key: &str| gsettings(path.as_deref(), sandboxed, schema, key).await;
    Caret { blink: get(CARET_KEY).await.and_then(|text| text.parse().ok()), cycle: get(CARET_TIME_KEY).await.and_then(|text| text.parse().ok()) }
}
fn combined(standard: Option<Option<Theme>>, gnome: Option<Option<Theme>>) -> Option<Option<Theme>> {
    if standard.is_none() && gnome.is_none() { None } else { Some(standard.flatten().or(gnome.flatten())) }
}
async fn bounded<T>(future: impl std::future::Future<Output = T>) -> Option<T> {
    futures_lite::future::race(async { Some(future.await) }, async {
        async_io::Timer::after(TIMEOUT).await;
        None
    })
    .await
}
async fn read_with<T>(connection: &zbus::Connection, namespace: &str, key: &str, answer: impl Fn(&Value<'_>, bool) -> Option<T>) -> Option<T> {
    for (method, legacy) in [("ReadOne", false), ("Read", true)] {
        if let Some(Ok(message)) = bounded(connection.call_method(Some(DEST), PATH, Some(IFACE), method, &(namespace, key))).await
            && let Ok(value) = message.body().deserialize::<OwnedValue>()
            && let Some(answer) = answer(&value, legacy)
        {
            return Some(answer);
        }
    }
    None
}
async fn read(connection: &zbus::Connection, namespace: &str, gnome: bool) -> Option<Option<Theme>> {
    read_with(connection, namespace, KEY, |value, legacy| reply(namespace, value, legacy, gnome)).await
}
fn rule(key: &'static str) -> zbus::Result<zbus::MatchRule<'static>> {
    Ok(zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(DEST)?
        .path(PATH)?
        .interface(IFACE)?
        .member("SettingChanged")?
        .arg(1, key)?
        .build())
}
fn owner_rule() -> zbus::Result<zbus::MatchRule<'static>> {
    Ok(zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender("org.freedesktop.DBus")?
        .interface("org.freedesktop.DBus")?
        .member("NameOwnerChanged")?
        .arg(0, DEST)?
        .build())
}
/// What `gsettings get schema key` prints, or `None`.
type Ask = Box<dyn Fn(&'static str, &'static str) -> Pin<Box<dyn Future<Output = Option<String>>>>>;
/// The one-shot reads used when the portal can't answer, each at most once per watcher: the
/// `gsettings` reads, and the motion settings files under the config folder.
pub(super) struct Fallbacks {
    theme_used: bool,
    layout_used: bool,
    icons_used: bool,
    motion_used: bool,
    text_scale_used: bool,
    desktop_used: bool,
    ask: Ask,
    config_home: Option<PathBuf>,
}
/// `$XDG_CONFIG_HOME`, or `~/.config` when that is empty or unset.
fn config_home() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").filter(|home| !home.is_empty()).map(|home| PathBuf::from(home).join(".config")))
}
impl Fallbacks {
    fn from_env() -> Self {
        Self {
            theme_used: false,
            layout_used: false,
            icons_used: false,
            motion_used: false,
            text_scale_used: false,
            desktop_used: false,
            ask: ask_gsettings(),
            config_home: config_home(),
        }
    }
    /// The desktop's own contrast and motion answers (Cinnamon's and GNOME's schemas), where the portal asks for no
    /// more contrast or has no motion answer of GNOME's.
    async fn desktop(&mut self, schemas: Schemas, answers: &mut Answers<'_>) {
        if std::mem::replace(&mut self.desktop_used, true) || schemas == Schemas::Other {
            return;
        }
        if answers.portal_contrast != Some(Contrast::High) {
            answers.desktop_contrast = desktop::high_contrast(schemas, |schema, key| self.get(schema, key))
                .await
                .map(|high| if high { Contrast::High } else { Contrast::Standard });
        }
        if schemas == Schemas::Cinnamon || answers.gnome_motion.is_none() {
            answers.desktop_motion = desktop::reduced_motion(schemas, |schema, key| self.get(schema, key)).await;
        }
    }
    /// The settings files' motion answer, for a session with no bus or a portal that knows none
    /// of the three motion keys.
    fn motion(&mut self, shared: &Shared) {
        if std::mem::replace(&mut self.motion_used, true) {
            return;
        }
        if let Some(reduced) = self.config_home.as_deref().and_then(reduced_motion_from_files) {
            shared.publish_motion(reduced);
        }
    }
    async fn get(&self, schema: &'static str, key: &'static str) -> Option<String> {
        (self.ask)(schema, key).await
    }
    async fn theme(&mut self, shared: &Shared, changed: &Changed) {
        if std::mem::replace(&mut self.theme_used, true) {
            return;
        }
        if let Some(text) = self.get(GNOME, KEY).await
            && let Some(answer) = decode(GNOME, &Value::from(text.as_str()), shared.gnome)
            && !changed.theme.get()
        {
            shared.publish(answer);
        }
    }
    async fn icons(&mut self) -> Option<String> {
        if std::mem::replace(&mut self.icons_used, true) {
            return None;
        }
        decode_icons(&Value::from(self.get(GNOME, ICONS_KEY).await?.as_str()))
    }
    async fn layout(&mut self) -> Option<String> {
        if std::mem::replace(&mut self.layout_used, true) {
            return None;
        }
        decode_layout(&Value::from(self.get(WM, LAYOUT_KEY).await?.as_str()))
    }
    /// The window layout and the icon theme, for a session without a portal to follow.
    async fn layout_and_icons(&mut self, shared: &Shared, changed: &Changed) {
        changed.publish_layout(shared, self.layout().await);
        changed.publish_icons(shared, self.icons().await);
    }
    /// The text size from the desktop's own schema, where the portal passed on none.
    async fn text_scale(&mut self, schemas: Schemas) -> Option<Option<f32>> {
        if std::mem::replace(&mut self.text_scale_used, true) {
            return None;
        }
        gsettings_text_scale(&self.get(schemas.text_scale_schema()?, TEXT_SCALE_KEY).await?)
    }
}
/// Asks this system's `gsettings`. From a Flatpak it runs on the host, where the desktop's settings are; the portal is
/// asked from inside, as it is meant to be.
fn ask_gsettings() -> Ask {
    let (path, sandboxed) = (std::env::var_os("PATH"), sandboxed());
    Box::new(move |schema, key| {
        let path = path.clone();
        Box::pin(async move { gsettings(path.as_deref(), sandboxed, schema, key).await })
    })
}
pub(super) async fn watch(shared: Arc<Shared>) {
    let gnome_caret = GnomeCaret::default();
    let caret = async {
        if let Some(schema) = caret_schema(&shared) {
            gnome_caret.follow_activation(&shared, || gsettings_caret(schema)).await;
        } else if let Some(config_home) = config_home() {
            follow_caret_files(&shared, &config_home).await;
        }
    };
    zip(caret, watch_portal(&shared, &gnome_caret)).await;
}
/// Publishes the caret blink of the settings files now and each time the app becomes active. The files are read on
/// another thread, so a slow disk doesn't hold up the portal's changes.
async fn follow_caret_files(shared: &Shared, config_home: &Path) {
    let mut files = GtkCaretFiles::default();
    loop {
        let config_home = config_home.to_path_buf();
        let blink;
        (files, blink) = blocking::unblock(move || {
            let blink = files.reread(&config_home);
            (files, blink)
        })
        .await;
        shared.publish_caret(blink);
        if shared.activated.1.recv().await.is_err() {
            return;
        }
    }
}
async fn watch_portal(shared: &Shared, gnome_caret: &GnomeCaret) {
    let mut retry = Duration::from_secs(5);
    let mut fallbacks = Fallbacks::from_env();
    loop {
        let mut connected = false;
        let _ = session(shared, gnome_caret, &mut fallbacks, &mut connected).await;
        // No session bus, no portal and an empty fallback all end here without a publish.
        shared.settle();
        if let Some(schema) = caret_schema(shared) {
            gnome_caret.ended(shared, || gsettings_caret(schema)).await;
        }
        if connected {
            retry = Duration::from_secs(5);
        }
        // Keep the last valid answer during disconnect; a new explicit no-preference clears it.
        async_io::Timer::after(retry).await;
        retry = (retry * 2).min(Duration::from_secs(300));
    }
}
// Keep Nix/profile PATH entries, but never execute a helper from a relative search folder.
fn tool_exe(path: Option<&std::ffi::OsStr>, name: &str) -> Option<std::path::PathBuf> {
    let dirs = path.map(std::env::split_paths).into_iter().flatten().filter(|p| p.is_absolute());
    dirs.chain(["/usr/bin", "/bin", "/usr/local/bin"].map(std::path::PathBuf::from)).map(|p| p.join(name)).find(|p| p.is_file())
}
/// Whether this is a Flatpak, which names itself in `/.flatpak-info`.
fn sandboxed() -> bool {
    Path::new("/.flatpak-info").exists()
}
/// What `gsettings get` prints for `key`, without its quotes; `None` without the tool or the key. It runs on the host
/// from a Flatpak (`sandboxed`).
async fn gsettings(path: Option<&std::ffi::OsStr>, sandboxed: bool, schema: &str, key: &str) -> Option<String> {
    let words = desktop::gsettings_get(sandboxed, schema, key);
    let (program, args) = words.split_first()?;
    let exe = tool_exe(path, program)?;
    let text = crate::process::capture(&exe, args, TIMEOUT).await?;
    Some(text.trim().trim_matches('\'').to_string())
}
async fn session(shared: &Shared, gnome_caret: &GnomeCaret, fallbacks: &mut Fallbacks, connected: &mut bool) -> Option<()> {
    let connection = match zbus::connection::Builder::session() {
        Ok(builder) => bounded(builder.method_timeout(TIMEOUT).build()).await.and_then(Result::ok),
        Err(_) => None,
    };
    let Some(connection) = connection else {
        // Contrast, motion and text size first: `wait_first` settles with the theme.
        let mut answers = Answers::default();
        fallbacks.desktop(shared.schemas, &mut answers).await;
        let text_scale = fallbacks.text_scale(shared.schemas).await;
        publish_first_reads(shared, fallbacks, &answers, text_scale);
        let changed = Changed::default();
        fallbacks.theme(shared, &changed).await;
        fallbacks.layout_and_icons(shared, &changed).await;
        return None;
    };
    watch_connection(shared, gnome_caret, fallbacks, connected, connection).await
}
enum Event {
    Setting(zbus::Result<zbus::Message>),
    Owner(zbus::Result<zbus::Message>),
    /// The motion keys as read again after a change of one.
    Motion(MotionReads),
}
/// What the portal has said changed since this session began. A first read still under way may answer with the older
/// value, so its answer for these is dropped.
#[derive(Default)]
struct Changed {
    /// Whether any setting followed here has changed, which shows that there is a portal to follow.
    any: Cell<bool>,
    theme: Cell<bool>,
    layout: Cell<bool>,
    icons: Cell<bool>,
    caret: Cell<Caret>,
}
impl Changed {
    /// Publishes the first answer for the window layout unless the portal has said a later one.
    fn publish_layout(&self, shared: &Shared, layout: Option<String>) {
        if let Some(layout) = layout.filter(|_| !self.layout.get()) {
            shared.publish_layout(layout);
        }
    }
    /// The same for the icon theme.
    fn publish_icons(&self, shared: &Shared, icons: Option<String>) {
        if let Some(icons) = icons.filter(|_| !self.icons.get()) {
            shared.publish_icons(icons);
        }
    }
}
/// The latest valid answer from each source of a setting that combines several namespaces.
#[derive(Default)]
struct Answers<'a> {
    standard: Option<Option<Theme>>,
    gnome: Option<Option<Theme>>,
    motion: Option<bool>,
    gnome_motion: Option<bool>,
    kde_motion: Option<bool>,
    /// The desktop's own schemas, read once (`Fallbacks::desktop`).
    desktop_motion: Option<bool>,
    portal_contrast: Option<Contrast>,
    /// The desktop's own schemas, read once where the portal asked for no more contrast.
    desktop_contrast: Option<Contrast>,
    /// Where changes of the caret keys of `caret_schema` go; `None` ignores them.
    gnome_caret: Option<&'a GnomeCaret>,
    /// Where changes are noted for the first reads still under way.
    changed: Option<&'a Changed>,
}
impl Answers<'_> {
    /// The motion keys as one: any asking for reduced motion wins, then any answering at
    /// all; `None` when none answers.
    fn reduced_motion(&self) -> Option<bool> {
        let answers = [self.motion, self.gnome_motion, self.kde_motion, self.desktop_motion];
        if answers.contains(&Some(true)) { Some(true) } else { answers.into_iter().flatten().next() }
    }
    /// The portal asking for more contrast wins; otherwise the desktop's own answer, then the portal's.
    fn contrast(&self) -> Option<Contrast> {
        if self.portal_contrast == Some(Contrast::High) { self.portal_contrast } else { self.desktop_contrast.or(self.portal_contrast) }
    }
    fn publish_motion(&self, shared: &Shared) {
        if let Some(reduced) = self.reduced_motion() {
            shared.publish_motion(reduced);
        }
    }
    /// Replaces the three motion answers with a fresh read and publishes them.
    fn reread_motion(&mut self, shared: &Shared, (motion, gnome_motion, kde_motion): MotionReads) {
        (self.motion, self.gnome_motion, self.kde_motion) = (motion, gnome_motion, kde_motion);
        self.publish_motion(shared);
    }
    /// Notes a change the portal has said, and in `slot` what the first reads need to know of it.
    fn note(&self, slot: impl FnOnce(&Changed)) {
        if let Some(changed) = self.changed {
            changed.any.set(true);
            slot(changed);
        }
    }
    /// Apply one `SettingChanged`; malformed values and other settings change nothing.
    fn apply(&mut self, shared: &Shared, namespace: &str, key: &str, value: &Value<'_>) {
        match (namespace, key) {
            (WM, LAYOUT_KEY) => {
                if let Some(layout) = decode_layout(value) {
                    self.note(|changed| changed.layout.set(true));
                    shared.publish_layout(layout);
                }
            }
            (GNOME, ICONS_KEY) => {
                if let Some(icons) = decode_icons(value) {
                    self.note(|changed| changed.icons.set(true));
                    shared.publish_icons(icons);
                }
            }
            (STANDARD, CONTRAST_KEY) => {
                if let Some(contrast) = decode_contrast(namespace, value) {
                    self.note(|_| ());
                    self.portal_contrast = Some(contrast);
                    if let Some(contrast) = self.contrast() {
                        shared.publish_contrast(contrast);
                    }
                }
            }
            (_, TEXT_SCALE_KEY) if shared.schemas.text_scale_schema() == Some(namespace) => {
                if let Some(scale) = decode_text_scale(value) {
                    self.note(|_| ());
                    shared.publish_text_scale(scale);
                }
            }
            (_, CARET_KEY | CARET_TIME_KEY) if caret_schema(shared) == Some(namespace) => {
                let mut caret = Caret::default();
                caret.apply(key, value);
                if caret.answered() {
                    self.note(|changed| changed.caret.set(caret.or(changed.caret.get())));
                }
                if let Some(gnome_caret) = self.gnome_caret {
                    gnome_caret.changed(shared, key, value);
                }
            }
            (STANDARD, MOTION_KEY) | (GNOME, ANIMATIONS_KEY) | (KDE, KDE_MOTION_KEY) => {
                let Some(reduced) = decode_motion(namespace, value) else { return };
                match namespace {
                    STANDARD => self.motion = Some(reduced),
                    GNOME => self.gnome_motion = Some(reduced),
                    _ => self.kde_motion = Some(reduced),
                }
                self.publish_motion(shared);
            }
            (STANDARD | GNOME, KEY) => {
                let Some(answer) = decode(namespace, value, shared.gnome) else { return };
                self.note(|changed| changed.theme.set(true));
                if namespace == STANDARD {
                    self.standard = Some(answer);
                } else {
                    self.gnome = Some(answer);
                }
                if let Some(answer) = combined(self.standard, self.gnome) {
                    shared.publish(answer);
                }
            }
            _ => {}
        }
    }
}
/// The three motion keys as read: the portal's, GNOME's and KDE's.
type MotionReads = (Option<bool>, Option<bool>, Option<bool>);
async fn read_motion(connection: &zbus::Connection) -> MotionReads {
    let (motion, (gnome_motion, kde_motion)) = zip(
        read_with(connection, STANDARD, MOTION_KEY, |value, legacy| motion_reply(STANDARD, value, legacy)),
        zip(
            read_with(connection, GNOME, ANIMATIONS_KEY, |value, legacy| motion_reply(GNOME, value, legacy)),
            read_with(connection, KDE, KDE_MOTION_KEY, |value, legacy| motion_reply(KDE, value, legacy)),
        ),
    )
    .await;
    (motion, gnome_motion, kde_motion)
}
fn is_motion_key(namespace: &str, key: &str) -> bool {
    matches!((namespace, key), (STANDARD, MOTION_KEY) | (GNOME, ANIMATIONS_KEY) | (KDE, KDE_MOTION_KEY))
}
async fn subscribe(connection: &zbus::Connection, rule: zbus::Result<zbus::MatchRule<'static>>, capacity: usize) -> Option<zbus::MessageStream> {
    bounded(zbus::MessageStream::for_match_rule(rule.ok()?, connection, Some(capacity))).await?.ok()
}
async fn next_event(settings: &mut [zbus::MessageStream], owners: &mut zbus::MessageStream) -> Option<Event> {
    let setting = futures_lite::future::poll_fn(|cx| {
        for stream in settings.iter_mut() {
            if let std::task::Poll::Ready(message) = stream.poll_next(cx) {
                return std::task::Poll::Ready(message.map(Event::Setting));
            }
        }
        std::task::Poll::Pending
    });
    futures_lite::future::race(setting, async { owners.next().await.map(Event::Owner) }).await
}
/// The text size as the portal passes it on, from the desktop's own schema only (`TEXT_SCALE_KEY`), then GNOME's
/// key, which a Cinnamon portal may pass on in place of its own.
async fn read_text_scale(connection: &zbus::Connection, schemas: Schemas) -> (Option<Option<f32>>, Option<Option<f32>>) {
    match schemas {
        Schemas::Gnome => (read_with(connection, GNOME, TEXT_SCALE_KEY, text_scale_reply).await, None),
        Schemas::Cinnamon => {
            zip(
                read_with(connection, desktop::CINNAMON_INTERFACE, TEXT_SCALE_KEY, text_scale_reply),
                read_with(connection, GNOME, TEXT_SCALE_KEY, text_scale_reply),
            )
            .await
        }
        Schemas::Other => (None, None),
    }
}
/// The caret keys of `schema` (`caret_schema`) as the portal passes them on; `None` asks for nothing.
async fn read_caret(connection: &zbus::Connection, shared: &Shared, schema: Option<&'static str>, gnome_caret: &GnomeCaret) -> Caret {
    let Some(schema) = schema else {
        return Caret::default();
    };
    let read = |key: &'static str| async move {
        let answer = read_with(connection, schema, key, |value, legacy| Caret::reply(key, value, legacy)).await;
        if let Some(answer) = answer {
            gnome_caret.first(shared, answer);
        }
        answer
    };
    let (blink, cycle) = zip(read(CARET_KEY), read(CARET_TIME_KEY)).await;
    Caret { blink: blink.and_then(|caret| caret.blink), cycle: cycle.and_then(|caret| caret.cycle) }
}
/// Publishes the contrast, motion and text scale of the first reads.
fn publish_first_reads(shared: &Shared, fallbacks: &mut Fallbacks, answers: &Answers<'_>, text_scale: Option<Option<f32>>) {
    if let Some(contrast) = answers.contrast() {
        shared.publish_contrast(contrast);
    }
    match answers.reduced_motion() {
        Some(reduced) => shared.publish_motion(reduced),
        // A portal that knows none of the keys (a bare window manager's) leaves the files to answer.
        None => fallbacks.motion(shared),
    }
    if let Some(scale) = text_scale {
        shared.publish_text_scale(scale);
    }
}
/// Runs both futures until `first` is done. Gives its output, and a future for the output of `second`.
async fn first_of_two<'a, A, B: 'a>(
    first: impl Future<Output = A>,
    second: impl Future<Output = B> + 'a,
) -> (A, Pin<Box<dyn Future<Output = B> + 'a>>) {
    let mut second = Box::pin(second);
    let mut early = None;
    let first = futures_lite::future::or(first, async {
        early = Some(second.as_mut().await);
        std::future::pending().await
    })
    .await;
    let rest = async move {
        match early {
            Some(output) => output,
            None => second.await,
        }
    };
    // Boxed as `dyn`, which leaves out what `first` borrowed.
    (first, Box::pin(rest))
}
/// Runs `reads` beside `changes`, then takes the changes already waiting. Gives the output of `reads` and the rest of
/// `changes`.
async fn beside_changes<'a, A>(
    reads: impl Future<Output = A>,
    changes: impl Future<Output = Option<()>> + 'a,
) -> (A, Pin<Box<dyn Future<Output = Option<()>> + 'a>>) {
    let (output, mut changes) = first_of_two(reads, changes).await;
    let ended = futures_lite::future::poll_once(&mut changes).await;
    let rest = async move {
        match ended {
            Some(end) => end,
            None => changes.await,
        }
    };
    (output, Box::pin(rest))
}
async fn watch_connection(
    shared: &Shared,
    gnome_caret: &GnomeCaret,
    fallbacks: &mut Fallbacks,
    connected: &mut bool,
    connection: zbus::Connection,
) -> Option<()> {
    // MatchRule installs before activation: unlike a proxy subscription it needs no current owner.
    let mut settings = [
        subscribe(&connection, rule(KEY), 64).await?,
        subscribe(&connection, rule(LAYOUT_KEY), 8).await?,
        subscribe(&connection, rule(ICONS_KEY), 8).await?,
        subscribe(&connection, rule(CONTRAST_KEY), 8).await?,
        subscribe(&connection, rule(MOTION_KEY), 8).await?,
        subscribe(&connection, rule(ANIMATIONS_KEY), 8).await?,
        subscribe(&connection, rule(KDE_MOTION_KEY), 8).await?,
        subscribe(&connection, rule(TEXT_SCALE_KEY), 8).await?,
        subscribe(&connection, rule(CARET_KEY), 8).await?,
        subscribe(&connection, rule(CARET_TIME_KEY), 8).await?,
    ];
    let mut owners = subscribe(&connection, owner_rule(), 8).await?;
    // Concurrent reads, so contrast, motion and text scale are known by the time the theme
    // settles `wait_first` without adding round trips before it.
    let reads = zip(
        zip(
            zip(read(&connection, STANDARD, shared.gnome), read(&connection, GNOME, shared.gnome)),
            zip(read_with(&connection, STANDARD, CONTRAST_KEY, contrast_reply), read_motion(&connection)),
        ),
        read_text_scale(&connection, shared.schemas),
    );
    // The caret is asked for at the same time, so a portal slow to start answers both or neither, but
    // the theme never waits for it.
    let ((((standard, gnome), (portal_contrast, (motion, gnome_motion, kde_motion))), (text_scale, gnome_text_scale)), caret) =
        first_of_two(reads, read_caret(&connection, shared, caret_schema(shared), gnome_caret)).await;
    let changed = Changed::default();
    let mut answers = Answers {
        standard,
        gnome,
        motion,
        gnome_motion,
        kde_motion,
        portal_contrast,
        gnome_caret: Some(gnome_caret),
        changed: Some(&changed),
        ..Answers::default()
    };
    // The desktop's own schemas answer before the theme settles `wait_first`, so the first frame has them too. The
    // caret's reads go on beside them.
    let schemas = async {
        fallbacks.desktop(shared.schemas, &mut answers).await;
        match text_scale {
            Some(scale) => Some(scale),
            None => fallbacks.text_scale(shared.schemas).await.or(gnome_text_scale),
        }
    };
    let (text_scale, caret) = first_of_two(schemas, caret).await;
    publish_first_reads(shared, fallbacks, &answers, text_scale);
    // The reads left can take seconds, so changes are followed beside them. The reads finish also when the portal goes
    // away, as each fallback is asked only once. `caret` is always polled beside the other reads: left alone, its timeout
    // could pass with the answer already there.
    let changes = follow(shared, &connection, &mut settings, &mut owners, &mut answers);
    if let Some(theme) = combined(standard, gnome) {
        shared.publish(theme);
        *connected = true;
        let caret = async {
            // Awaited first, so a change that comes meanwhile counts.
            let caret = caret.await;
            take_caret(shared, gnome_caret, changed.caret.get().or(caret)).await;
        };
        let rest = zip(read_after_theme(shared, fallbacks, &connection, &changed), caret);
        return zip(rest, changes).await.1;
    }
    let settle = async {
        fallbacks.theme(shared, &changed).await;
        // No theme comes from this read, so `wait_first` must not wait for the caret.
        shared.settle();
    };
    let (((), caret), mut changes) = beside_changes(zip(settle, caret), changes).await;
    // A change of any setting shows, as an answer for the caret does, that there is a portal to follow.
    let followed = || changed.any.get() || caret.answered();
    if !followed() {
        ((), changes) = beside_changes(fallbacks.layout_and_icons(shared, &changed), changes).await;
        if !followed() {
            return None;
        }
    }
    *connected = true;
    let caret = take_caret(shared, gnome_caret, changed.caret.get().or(caret));
    let rest = zip(read_after_theme(shared, fallbacks, &connection, &changed), caret);
    zip(rest, changes).await.1
}
/// Takes the caret's first answers of a portal session, on a desktop with a `caret_schema` only.
async fn take_caret(shared: &Shared, gnome_caret: &GnomeCaret, caret: Caret) {
    if let Some(schema) = caret_schema(shared) {
        gnome_caret.answered(shared, caret, || gsettings_caret(schema)).await;
    }
}
/// Reads the settings `wait_first` never waits for, once it is settled: the window layout and the icon theme.
async fn read_after_theme(shared: &Shared, fallbacks: &mut Fallbacks, connection: &zbus::Connection, changed: &Changed) {
    let layout = match read_with(connection, WM, LAYOUT_KEY, layout_reply).await {
        Some(layout) => Some(layout),
        None => fallbacks.layout().await,
    };
    changed.publish_layout(shared, layout);
    let icons = match read_with(connection, GNOME, ICONS_KEY, icons_reply).await {
        Some(icons) => Some(icons),
        None => fallbacks.icons().await,
    };
    changed.publish_icons(shared, icons);
}
/// Follows the settings after the first theme until the portal's owner goes away or a stream ends.
async fn follow(
    shared: &Shared,
    connection: &zbus::Connection,
    settings: &mut [zbus::MessageStream],
    owners: &mut zbus::MessageStream,
    answers: &mut Answers<'_>,
) -> Option<()> {
    // The motion keys being read again, which can take seconds, beside the other changes.
    let mut motion = None;
    // Whether a motion key changed since that read began, which makes its answer void.
    let mut motion_due = false;
    loop {
        let reread = async {
            // Polled once no event is waiting, so one read serves all the changes taken before it.
            if motion.is_none() && std::mem::take(&mut motion_due) {
                motion = Some(Box::pin(read_motion(connection)));
            }
            match motion.as_mut() {
                Some(reads) => Some(Event::Motion(reads.await)),
                None => std::future::pending().await,
            }
        };
        let event = futures_lite::future::or(next_event(settings, owners), reread).await?;
        let message = match event {
            Event::Motion(reads) => {
                motion = None;
                if !motion_due {
                    answers.reread_motion(shared, reads);
                }
                continue;
            }
            Event::Owner(message) => {
                // Activation is already covered by the initial read. Loss/replacement reconnects.
                if let Ok((_, old, _)) = message.ok()?.body().deserialize::<(String, String, String)>()
                    && !old.is_empty()
                {
                    return None;
                }
                continue;
            }
            Event::Setting(message) => message.ok()?,
        };
        if let Ok((namespace, key, value)) = message.body().deserialize::<(String, String, OwnedValue)>() {
            if is_motion_key(&namespace, &key) {
                // KDE announces a new animation speed only as `reduced-motion`, and its own key has
                // no value while the speed is at its default, so all three keys are read again
                // rather than kept at what they last said.
                answers.note(|_| ());
                motion_due = true;
            } else {
                answers.apply(shared, &namespace, &key, &value);
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::{
        ANIMATIONS_KEY, Answers, CARET_KEY, CARET_TIME_KEY, Caret, Fallbacks, GNOME, GnomeCaret, KDE, KDE_MOTION_KEY, MOTION_KEY, STANDARD, Schemas,
        decode, decode_motion,
    };
    use crate::appearance::is_gnome_session;
    use crate::appearance::{CaretBlink, Shared, Theme, Watcher};
    use craft_testkit::deadline::with_deadline;
    use std::cell::Cell;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use std::time::Duration;
    // Production LoopCraft read the portal's contrast only when it asked for more (c4e01b3): its "no preference" leaves
    // the answer to the desktop's own schemas (Cinnamon's theme, GNOME's switch), which answer only through `gsettings`.
    #[test]
    fn the_portal_asking_for_more_contrast_wins_and_otherwise_the_desktop_answers() {
        use crate::appearance::Contrast::{High, Standard};
        let of = |portal_contrast, desktop_contrast| Answers { portal_contrast, desktop_contrast, ..Answers::default() }.contrast();
        assert_eq!(of(Some(High), Some(Standard)), Some(High));
        assert_eq!(of(Some(Standard), Some(High)), Some(High));
        assert_eq!(of(None, Some(High)), Some(High));
        assert_eq!(of(Some(Standard), None), Some(Standard));
        assert_eq!(of(None, None), None);
    }
    // A hang guard only: each wait under it ends at a message the worker sends, so a run that works
    // never reaches the limit.
    const HANG_GUARD: Duration = Duration::from_secs(60);
    use zbus::zvariant::Value;
    fn caret(shared: &Shared) -> Option<CaretBlink> {
        CaretBlink::from_code(shared.caret.load(Ordering::Acquire))
    }
    fn text(slot: &std::sync::Mutex<Option<String>>) -> Option<String> {
        slot.lock().unwrap().clone()
    }
    // GNOME's two caret keys make one blink, whichever changes; a malformed value keeps the last one,
    // and another desktop's portal answering GNOME's keys changes nothing.
    #[test]
    fn gnome_caret_keys_make_one_blink() {
        let mut shared = Shared::new(false, Box::new(|| {}));
        let gnome_caret = GnomeCaret::default();
        let mut answers = Answers { gnome_caret: Some(&gnome_caret), ..Answers::default() };
        (shared.gnome, shared.schemas) = (false, Schemas::Other);
        answers.apply(&shared, GNOME, CARET_KEY, &Value::Bool(false));
        assert_eq!(caret(&shared), None, "not a GNOME session");

        shared.gnome = true;
        answers.apply(&shared, GNOME, CARET_KEY, &Value::U32(0));
        assert_eq!(caret(&shared), None, "a malformed switch is no answer");
        answers.apply(&shared, GNOME, CARET_TIME_KEY, &Value::I32(1800));
        let slow = CaretBlink::from_millis(900, 900);
        assert_eq!(caret(&shared), slow, "the time is a whole blink");
        answers.apply(&shared, GNOME, CARET_KEY, &Value::Bool(false));
        assert_eq!(caret(&shared), Some(CaretBlink::STEADY));
        answers.apply(&shared, GNOME, CARET_KEY, &Value::from("true"));
        assert_eq!(caret(&shared), Some(CaretBlink::STEADY), "a malformed value keeps the last one");
        answers.apply(&shared, GNOME, CARET_KEY, &Value::Bool(true));
        assert_eq!(caret(&shared), slow, "the time is kept while blinking is off");

        // The legacy `Read` wraps the value once more.
        let wrapped = Value::Value(Box::new(Value::Bool(false)));
        assert_eq!(Caret::reply(CARET_KEY, &wrapped, true), Some(Caret { blink: Some(false), cycle: None }));
        assert_eq!(Caret::reply(CARET_KEY, &Value::U32(0), false), None);
    }
    // Missing portal keys use the fallback on startup, replacement, and activation.
    #[test]
    fn gsettings_fills_in_the_caret_keys_the_portal_lacks() {
        use futures_lite::future::{block_on, poll_once};
        let wakes = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&wakes);
        let mut shared = Shared::new(
            false,
            Box::new(move || {
                count.fetch_add(1, Ordering::Relaxed);
            }),
        );
        shared.gnome = true;
        let (asked, says) = (Cell::new(0), Cell::new(Caret { blink: Some(false), cycle: Some(1200) }));
        let gsettings = async || {
            asked.set(asked.get() + 1);
            says.get()
        };
        let gnome_caret = GnomeCaret::default();
        block_on(gnome_caret.fill(&shared, gsettings));
        assert_eq!((asked.get(), caret(&shared)), (0, None), "the portal answers first");
        block_on(gnome_caret.ended(&shared, gsettings));
        assert_eq!((asked.get(), caret(&shared)), (1, Some(CaretBlink::STEADY)));
        block_on(gnome_caret.ended(&shared, gsettings));
        assert_eq!(asked.get(), 1, "a retry without portal answers keeps the cache");
        gnome_caret.changed(&shared, CARET_TIME_KEY, &Value::I32(1800));
        assert_eq!(caret(&shared), Some(CaretBlink::STEADY), "a changed time does not blink a steady caret");

        // The loop never ends while the watcher lives, so one poll runs it until it waits for the next activation.
        says.set(Caret { blink: Some(true), cycle: Some(1200) });
        assert!(shared.activated.0.try_send(()).is_ok());
        assert_eq!(block_on(poll_once(gnome_caret.follow_activation(&shared, gsettings))), None);
        assert_eq!((asked.get(), caret(&shared)), (2, CaretBlink::from_millis(900, 900)), "the portal's time wins");
        says.set(Caret::default());
        assert!(shared.activated.0.try_send(()).is_ok());
        assert_eq!(block_on(poll_once(gnome_caret.follow_activation(&shared, gsettings))), None);
        assert_eq!((asked.get(), caret(&shared)), (3, CaretBlink::from_millis(900, 900)), "a failed read keeps the last one");

        gnome_caret.changed(&shared, CARET_KEY, &Value::Bool(false));
        block_on(gnome_caret.fill(&shared, gsettings));
        assert_eq!((asked.get(), caret(&shared)), (3, Some(CaretBlink::STEADY)), "the portal has both keys");

        block_on(gnome_caret.answered(&shared, Caret { blink: Some(false), cycle: Some(1600) }, gsettings));
        assert_eq!((asked.get(), caret(&shared)), (3, Some(CaretBlink::STEADY)));
        says.set(Caret { blink: Some(true), cycle: None });
        block_on(gnome_caret.ended(&shared, gsettings));
        assert_eq!((asked.get(), caret(&shared)), (3, Some(CaretBlink::STEADY)), "a disconnect keeps the last answers");
        assert!(shared.activated.0.try_send(()).is_ok());
        assert_eq!(block_on(poll_once(gnome_caret.follow_activation(&shared, gsettings))), None);
        let fallback = CaretBlink::from_millis(800, 800);
        assert_eq!((asked.get(), caret(&shared)), (4, fallback), "activation during an outage reads the fallback");
        block_on(gnome_caret.answered(&shared, Caret::default(), gsettings));
        assert_eq!((asked.get(), caret(&shared)), (5, fallback), "missing keys use the fallback or their last value");
        assert_eq!(wakes.load(Ordering::Relaxed), 0, "an inactive watcher updates its cache without waking");
    }

    #[test]
    fn an_older_caret_read_cannot_replace_a_newer_answer() {
        use futures_lite::future::{block_on, poll_once};

        let shared = Shared::new(false, Box::new(|| {}));
        let gnome_caret = GnomeCaret::default();
        gnome_caret.asked.set(true);
        let (send_older, older_answer) = async_channel::bounded(1);
        let (send_newer, newer_answer) = async_channel::bounded(1);
        let mut older = std::pin::pin!(gnome_caret.fill(&shared, async || older_answer.recv().await.unwrap()));
        let mut newer = std::pin::pin!(gnome_caret.fill(&shared, async || newer_answer.recv().await.unwrap()));
        assert_eq!(block_on(poll_once(older.as_mut())), None);
        assert_eq!(block_on(poll_once(newer.as_mut())), None);

        send_newer.try_send(Caret { blink: Some(true), cycle: Some(1600) }).unwrap();
        assert_eq!(block_on(poll_once(newer.as_mut())), Some(()));
        let latest = CaretBlink::from_millis(800, 800);
        assert_eq!(caret(&shared), latest);

        send_older.try_send(Caret { blink: Some(false), cycle: Some(1200) }).unwrap();
        assert_eq!(block_on(poll_once(older.as_mut())), Some(()));
        assert_eq!(caret(&shared), latest);

        // The portal's own change while a read runs stands, also once its session ends.
        let (send, answer) = async_channel::bounded(1);
        let gsettings = async || answer.recv().await.unwrap();
        let mut pending = std::pin::pin!(gnome_caret.fill(&shared, gsettings));
        assert_eq!(block_on(poll_once(pending.as_mut())), None);
        gnome_caret.changed(&shared, CARET_KEY, &Value::Bool(false));
        block_on(gnome_caret.ended(&shared, gsettings));
        send.try_send(Caret { blink: Some(true), cycle: Some(1600) }).unwrap();
        assert_eq!(block_on(poll_once(pending.as_mut())), Some(()));
        assert_eq!(caret(&shared), Some(CaretBlink::STEADY));
    }
    // A portal attempt that ends while gsettings is being read leaves that read to count: nothing else would ask again
    // before the next activation.
    #[test]
    fn a_running_caret_read_counts_when_the_portal_session_ends() {
        use futures_lite::future::{block_on, poll_once};

        let answer = Caret { blink: Some(true), cycle: Some(1600) };
        // Without a portal, and with a portal session that had one of the keys before the read began.
        for session_had in [Caret::default(), Caret { blink: None, cycle: Some(1800) }] {
            let shared = Shared::new(false, Box::new(|| {}));
            let gnome_caret = GnomeCaret::default();
            block_on(gnome_caret.answered(&shared, session_had, async || Caret { blink: Some(false), cycle: None }));
            assert_eq!(caret(&shared), Some(CaretBlink::STEADY));

            let (send, sent) = async_channel::bounded(1);
            let reads = Cell::new(0);
            let gsettings = async || {
                reads.set(reads.get() + 1);
                sent.recv().await.unwrap()
            };
            let mut running = std::pin::pin!(gnome_caret.fill(&shared, gsettings));
            assert_eq!(block_on(poll_once(running.as_mut())), None);
            block_on(gnome_caret.ended(&shared, gsettings));
            send.try_send(answer).unwrap();
            assert_eq!(block_on(poll_once(running.as_mut())), Some(()));
            assert_eq!((reads.get(), caret(&shared)), (1, CaretBlink::from_millis(800, 800)), "{session_had:?}");
        }
    }
    // A retry can receive a portal answer before or after an activation reads the fallback.
    #[test]
    fn first_caret_answers_take_precedence_over_fallback_reads() {
        use futures_lite::future::{block_on, poll_once};

        let gsettings = async || Caret { blink: Some(true), cycle: Some(1200) };
        for fallback_first in [false, true] {
            let shared = Shared::new(false, Box::new(|| {}));
            let gnome_caret = GnomeCaret::default();
            block_on(gnome_caret.answered(&shared, Caret { blink: Some(true), cycle: Some(1600) }, gsettings));
            block_on(gnome_caret.ended(&shared, gsettings));

            if fallback_first {
                block_on(gnome_caret.fill(&shared, gsettings));
                assert_eq!(caret(&shared), CaretBlink::from_millis(600, 600), "the fallback publishes first");
            }
            let before = caret(&shared);
            gnome_caret.first(&shared, Caret { blink: Some(false), cycle: None });
            assert_eq!(caret(&shared), before, "one portal answer waits to publish");
            gnome_caret.changed(&shared, CARET_TIME_KEY, &Value::I32(1800));
            assert_eq!(caret(&shared), Some(CaretBlink::STEADY), "the time signal uses the portal switch");

            if !fallback_first {
                assert!(shared.activated.0.try_send(()).is_ok(), "activation is queued");
                assert_eq!(block_on(poll_once(gnome_caret.follow_activation(&shared, gsettings))), None, "activation waits again");
                assert_eq!(caret(&shared), Some(CaretBlink::STEADY), "activation keeps the portal switch");
            }

            gnome_caret.first(&shared, Caret { blink: None, cycle: Some(1200) });
            gnome_caret.changed(&shared, CARET_KEY, &Value::Bool(true));
            assert_eq!(caret(&shared), CaretBlink::from_millis(900, 900), "the time signal outlasts the older reply");
        }
    }
    #[test]
    fn first_caret_answers_wait_for_a_change_in_the_current_session() {
        use futures_lite::future::block_on;

        let gsettings = async || Caret::default();
        let shared = Shared::new(false, Box::new(|| {}));
        let gnome_caret = GnomeCaret::default();
        block_on(gnome_caret.answered(&shared, Caret { blink: Some(true), cycle: Some(1600) }, gsettings));
        gnome_caret.changed(&shared, CARET_TIME_KEY, &Value::I32(1800));
        block_on(gnome_caret.ended(&shared, gsettings));

        let before = caret(&shared);
        gnome_caret.changed(&shared, CARET_TIME_KEY, &Value::Bool(false));
        gnome_caret.first(&shared, Caret { blink: Some(false), cycle: None });
        assert_eq!(caret(&shared), before);
        gnome_caret.first(&shared, Caret { blink: None, cycle: Some(1200) });
        assert_eq!(caret(&shared), before);

        gnome_caret.changed(&shared, CARET_KEY, &Value::Bool(true));
        assert_eq!(caret(&shared), CaretBlink::from_millis(600, 600));
    }
    // A time alone would blink a caret whose switch, still being read, may be off.
    #[test]
    fn a_first_caret_time_waits_for_the_switch_through_activation_and_a_malformed_change() {
        use futures_lite::future::{block_on, poll_once};

        let gsettings = async || Caret::default();
        let time = Caret { blink: None, cycle: Some(1800) };
        for (attempt, first_attempt) in [("the first attempt", true), ("a retry", false)] {
            let waiting = || {
                let shared = Shared::new(false, Box::new(|| {}));
                let gnome_caret = GnomeCaret::default();
                if !first_attempt {
                    block_on(gnome_caret.ended(&shared, gsettings));
                }
                gnome_caret.first(&shared, time);
                assert!(shared.activated.0.try_send(()).is_ok(), "activation is queued");
                assert_eq!(block_on(poll_once(gnome_caret.follow_activation(&shared, gsettings))), None);
                assert_eq!(caret(&shared), None, "{attempt}: activation publishes no time alone");
                gnome_caret.changed(&shared, CARET_KEY, &Value::U32(0));
                assert_eq!(caret(&shared), None, "{attempt}: a malformed change publishes no time alone");
                (shared, gnome_caret)
            };
            let (shared, gnome_caret) = waiting();
            block_on(gnome_caret.answered(&shared, Caret { blink: Some(false), cycle: Some(1800) }, gsettings));
            assert_eq!(caret(&shared), Some(CaretBlink::STEADY), "{attempt}");

            let (shared, gnome_caret) = waiting();
            block_on(gnome_caret.ended(&shared, gsettings));
            assert_eq!(caret(&shared), CaretBlink::from_millis(900, 900), "{attempt}: the time counts once no switch can come");
        }

        let shared = Shared::new(false, Box::new(|| {}));
        let gnome_caret = GnomeCaret::default();
        gnome_caret.first(&shared, Caret { blink: Some(false), cycle: None });
        block_on(gnome_caret.fill(&shared, gsettings));
        assert_eq!(caret(&shared), Some(CaretBlink::STEADY), "no time can change a steady caret");
    }
    /// A settings portal at the other end of a socket, and what the watcher under test published from it.
    struct Portal {
        connection: zbus::Connection,
        has: Vec<(&'static str, &'static str, Value<'static>)>,
        /// The keys whose calls wait in `held` instead of being answered.
        holds: Cell<&'static [&'static str]>,
        held: std::cell::RefCell<Vec<zbus::Message>>,
        shared: Shared,
        wakes: async_channel::Receiver<()>,
    }
    impl Portal {
        async fn answer(&self, call: &zbus::Message) -> zbus::Result<()> {
            let (namespace, key): (String, String) = call.body().deserialize()?;
            match self.has.iter().find(|(space, name, _)| (*space, *name) == (namespace.as_str(), key.as_str())) {
                Some((_, _, value)) => self.connection.reply(&call.header(), value).await,
                None => self.connection.reply_error(&call.header(), "org.freedesktop.portal.Error.NotFound", &"no such setting").await,
            }
        }
        async fn serve(&self) -> zbus::Result<()> {
            use futures_lite::StreamExt;
            let mut calls = zbus::MessageStream::from(&self.connection);
            while let Some(call) = calls.next().await {
                let call = call?;
                if call.message_type() != zbus::message::Type::MethodCall {
                    continue;
                }
                let (_, key): (String, String) = call.body().deserialize()?;
                if self.holds.get().contains(&key.as_str()) {
                    self.held.borrow_mut().push(call);
                    // So `until` sees it.
                    (self.shared.wake)();
                } else {
                    self.answer(&call).await?;
                }
            }
            Ok(())
        }
        /// Tells the watcher that the user changed `key` to `value`.
        async fn changes(&self, namespace: &str, key: &str, value: Value<'_>) -> zbus::Result<()> {
            self.connection.emit_signal(None::<&str>, super::PATH, super::IFACE, "SettingChanged", &(namespace, key, value)).await
        }
        /// Answers the calls held so far, and each later one as it comes.
        async fn release(&self) -> zbus::Result<()> {
            self.holds.set(&[]);
            for call in self.held.take() {
                self.answer(&call).await?;
            }
            Ok(())
        }
        /// Waits until the watcher has published what `reached` asks for.
        async fn until(&self, reached: impl Fn(&Shared) -> bool) {
            while !reached(&self.shared) {
                let _ = self.wakes.recv().await;
            }
        }
    }
    /// Fallbacks that count as used, so a test never runs this system's `gsettings`.
    fn used_fallbacks() -> Fallbacks {
        Fallbacks {
            theme_used: true,
            layout_used: true,
            icons_used: true,
            motion_used: true,
            text_scale_used: true,
            desktop_used: true,
            ask: Box::new(|_, _| Box::pin(std::future::ready(None))),
            config_home: None,
        }
    }
    /// Runs `with_portal_on` on a GNOME desktop, or on one with no schemas of its own.
    fn with_portal<T: Send + 'static>(
        gnome: bool,
        has: Vec<(&'static str, &'static str, Value<'static>)>,
        holds_caret: bool,
        user: impl AsyncFnOnce(&Portal) -> zbus::Result<T> + Send + 'static,
    ) -> zbus::Result<(T, bool)> {
        with_portal_on(if gnome { Schemas::Gnome } else { Schemas::Other }, has, holds_caret, user)
    }
    /// Runs `with_portal_and` with `used_fallbacks`.
    fn with_portal_on<T: Send + 'static>(
        schemas: Schemas,
        has: Vec<(&'static str, &'static str, Value<'static>)>,
        holds_caret: bool,
        user: impl AsyncFnOnce(&Portal) -> zbus::Result<T> + Send + 'static,
    ) -> zbus::Result<(T, bool)> {
        with_portal_and(schemas, has, holds_caret, used_fallbacks, user)
    }
    /// Runs one watcher session against a portal that has the settings `has`, on the desktop of `schemas`, until `user` is
    /// done. Gives its output and whether the session counted as connected, or an error when the session ends first.
    fn with_portal_and<T: Send + 'static>(
        schemas: Schemas,
        has: Vec<(&'static str, &'static str, Value<'static>)>,
        holds_caret: bool,
        fallbacks: impl FnOnce() -> Fallbacks + Send + 'static,
        user: impl AsyncFnOnce(&Portal) -> zbus::Result<T> + Send + 'static,
    ) -> zbus::Result<(T, bool)> {
        use futures_lite::future::{block_on, or, zip};
        use zbus::connection::Builder;

        let run = move || async move {
            let (app_end, portal_end) = std::os::unix::net::UnixStream::pair()?;
            let app = Builder::async_io_unix_stream(app_end).p2p().build();
            let portal = Builder::async_io_unix_stream(portal_end).server(zbus::Guid::generate())?.p2p().build();
            let (app, portal) = zip(app, portal).await;
            let app = app?;
            let (woken, wakes) = async_channel::unbounded();
            let mut shared = Shared::new(
                true,
                Box::new(move || {
                    let _ = woken.try_send(());
                }),
            );
            shared.gnome = schemas == Schemas::Gnome;
            shared.schemas = schemas;
            let holds: &[&str] = if holds_caret { &[CARET_KEY, CARET_TIME_KEY] } else { &[] };
            let portal = Portal { connection: portal?, has, holds: Cell::new(holds), held: Default::default(), shared, wakes };
            let mut fallbacks = fallbacks();
            let gnome_caret = GnomeCaret::default();
            let mut connected = false;
            let session = async {
                super::watch_connection(&portal.shared, &gnome_caret, &mut fallbacks, &mut connected, app).await;
                Err(zbus::Error::Failure("the session ended".to_owned()))
            };
            let serve = async {
                portal.serve().await?;
                Err(zbus::Error::Failure("the portal ended".to_owned()))
            };
            let output = or(user(&portal), or(serve, session)).await?;
            Ok((output, connected))
        };
        with_deadline(HANG_GUARD, "the portal session", move || block_on(run()))
    }
    // A portal that has the caret's keys and no color scheme is still read and followed, and so is the rest of what it has.
    #[test]
    fn a_portal_without_a_color_scheme_is_followed_for_the_caret() -> Result<(), Box<dyn std::error::Error>> {
        let has = vec![
            (GNOME, CARET_KEY, Value::Bool(true)),
            (GNOME, CARET_TIME_KEY, Value::I32(1800)),
            (super::WM, super::LAYOUT_KEY, Value::from("close:")),
        ];
        let (first, connected) = with_portal(true, has, false, async |portal| {
            portal.until(|shared| caret(shared).is_some() && shared.layout.lock().unwrap().is_some()).await;
            let settled = *portal.shared.settled.lock().unwrap();
            let layout = portal.shared.layout.lock().unwrap().clone();
            let first = (caret(&portal.shared), layout, settled);
            let change = (GNOME, CARET_KEY, Value::Bool(false));
            portal.connection.emit_signal(None::<&str>, super::PATH, super::IFACE, "SettingChanged", &change).await?;
            portal.until(|shared| caret(shared) == Some(CaretBlink::STEADY)).await;
            Ok(first)
        })?;
        let (blink, layout, settled) = first;
        assert_eq!(blink, CaretBlink::from_millis(900, 900));
        assert_eq!(layout.as_deref(), Some("close:"), "the portal's own layout, not only the fallback's");
        assert!(settled, "a caller waiting for the theme is let go");
        assert!(connected, "a session that is followed counts as connected");
        Ok(())
    }
    // Cinnamon's caret comes from its own schema, at the start and on a change; GNOME's keys in the same portal hold
    // another desktop's values.
    #[test]
    fn cinnamon_blinks_the_caret_as_its_own_schema_says() -> Result<(), Box<dyn std::error::Error>> {
        let cinnamon = super::desktop::CINNAMON_INTERFACE;
        let has = vec![
            (GNOME, CARET_KEY, Value::Bool(false)),
            (GNOME, CARET_TIME_KEY, Value::I32(1000)),
            (cinnamon, CARET_KEY, Value::Bool(true)),
            (cinnamon, CARET_TIME_KEY, Value::I32(1800)),
        ];
        let (blinks, connected) = with_portal_on(Schemas::Cinnamon, has, false, async move |portal| {
            portal.until(|shared| caret(shared).is_some()).await;
            let first = caret(&portal.shared);
            // Taken by mistake, GNOME's switch would leave the caret steady also after Cinnamon's time.
            for change in [(GNOME, CARET_KEY, Value::Bool(false)), (cinnamon, CARET_TIME_KEY, Value::I32(1600))] {
                portal.connection.emit_signal(None::<&str>, super::PATH, super::IFACE, "SettingChanged", &change).await?;
            }
            portal.until(|shared| caret(shared) != first).await;
            let second = caret(&portal.shared);
            let change = (cinnamon, CARET_KEY, Value::Bool(false));
            portal.connection.emit_signal(None::<&str>, super::PATH, super::IFACE, "SettingChanged", &change).await?;
            portal.until(|shared| caret(shared) == Some(CaretBlink::STEADY)).await;
            Ok((first, second))
        })?;
        assert_eq!(blinks, (CaretBlink::from_millis(900, 900), CaretBlink::from_millis(800, 800)), "GNOME's keys change nothing");
        assert!(connected, "a session that is followed counts as connected");
        Ok(())
    }
    // A portal slow to answer for the caret doesn't hold the theme back, and the caret still comes. A theme that waited
    // for the caret would come only after the caret's calls were given up, and answering them then gives no caret.
    #[test]
    fn the_theme_does_not_wait_for_the_carets_keys() -> Result<(), Box<dyn std::error::Error>> {
        // The unusual cycle avoids matching the host's gsettings fallback.
        let has = vec![(STANDARD, super::KEY, Value::U32(1)), (GNOME, CARET_KEY, Value::Bool(true)), (GNOME, CARET_TIME_KEY, Value::I32(1846))];
        let (early, _) = with_portal(true, has, true, async |portal| {
            portal.until(|shared| shared.get() == Some(Theme::Dark)).await;
            let at_theme = caret(&portal.shared);
            portal.release().await?;
            portal.until(|shared| caret(shared) == CaretBlink::from_millis(923, 923)).await;
            Ok(at_theme)
        })?;
        assert_eq!(early, None, "the theme comes while the caret's calls are unanswered");
        Ok(())
    }
    // A theme and a caret changed while the caret's first calls are unanswered come at once, and the older answers don't
    // undo the change. Changes that waited for the calls would not come, as the calls are answered only after them.
    #[test]
    fn changes_do_not_wait_for_the_carets_first_answers() -> Result<(), Box<dyn std::error::Error>> {
        let caret_keys = || vec![(GNOME, CARET_KEY, Value::Bool(false)), (GNOME, CARET_TIME_KEY, Value::I32(1846))];
        let mut with_scheme = caret_keys();
        with_scheme.push((STANDARD, super::KEY, Value::U32(1)));
        for (had, has) in [("a color scheme", with_scheme), ("no color scheme", caret_keys())] {
            let (last, _) = with_portal(true, has, true, async |portal| {
                portal.until(|_| !portal.held.borrow().is_empty()).await;
                portal.changes(STANDARD, super::KEY, Value::U32(2)).await?;
                portal.until(|shared| shared.get() == Some(Theme::Light)).await;
                portal.changes(GNOME, CARET_TIME_KEY, Value::I32(1800)).await?;
                portal.until(|shared| caret(shared) == CaretBlink::from_millis(900, 900)).await;
                portal.release().await?;
                portal.until(|shared| caret(shared) == Some(CaretBlink::STEADY)).await;
                portal.changes(GNOME, CARET_KEY, Value::Bool(true)).await?;
                portal.until(|shared| caret(shared) != Some(CaretBlink::STEADY)).await;
                Ok(caret(&portal.shared))
            })?;
            assert_eq!(last, CaretBlink::from_millis(900, 900), "{had}: the changed time stands, not the 1846 ms of the older answer");
        }
        Ok(())
    }
    // Without learning the switch reply as it arrives, the timing change makes the disabled caret blink.
    #[test]
    fn a_timing_change_keeps_the_caret_steady_while_the_first_timing_read_waits() -> Result<(), Box<dyn std::error::Error>> {
        let has = vec![(STANDARD, super::KEY, Value::U32(1)), (GNOME, CARET_KEY, Value::Bool(false)), (GNOME, CARET_TIME_KEY, Value::I32(1846))];
        let (blink, _) = with_portal(true, has, false, async |portal| {
            portal.holds.set(&[CARET_TIME_KEY]);
            portal.until(|_| portal.held.borrow().len() == 1).await;
            portal.changes(STANDARD, super::KEY, Value::U32(2)).await?;
            portal.until(|shared| shared.get() == Some(Theme::Light)).await;
            portal.changes(GNOME, CARET_TIME_KEY, Value::I32(1800)).await?;
            portal.until(|shared| caret(shared).is_some()).await;
            Ok(caret(&portal.shared))
        })?;
        assert_eq!(blink, Some(CaretBlink::STEADY));
        Ok(())
    }
    // Without the correction, the caret keeps blinking and the test ends at its hang guard.
    #[test]
    fn the_first_switch_reply_corrects_a_blink_while_the_timing_read_waits() -> Result<(), Box<dyn std::error::Error>> {
        let has = vec![(STANDARD, super::KEY, Value::U32(1)), (GNOME, CARET_KEY, Value::Bool(false)), (GNOME, CARET_TIME_KEY, Value::I32(1846))];
        let (still_held, _) = with_portal(true, has, true, async |portal| {
            portal.until(|_| portal.held.borrow().len() == 2).await;
            portal.changes(GNOME, CARET_TIME_KEY, Value::I32(1800)).await?;
            portal.until(|shared| caret(shared) == CaretBlink::from_millis(900, 900)).await;
            let switch = {
                let mut held = portal.held.borrow_mut();
                let index = held.iter().position(|call| call.body().deserialize::<(String, String)>().unwrap().1 == CARET_KEY).unwrap();
                held.remove(index)
            };
            portal.answer(&switch).await?;
            portal.until(|shared| caret(shared) == Some(CaretBlink::STEADY)).await;
            Ok(portal.held.borrow().len())
        })?;
        assert_eq!(still_held, 1);
        Ok(())
    }
    // A portal that had no answer is followed once it says that the color scheme changed. A session that ended instead gives
    // an error.
    #[test]
    fn a_changed_color_scheme_keeps_the_session() -> Result<(), Box<dyn std::error::Error>> {
        // Only the layout answers, so its arrival shows that the caret's calls have failed and the session goes on.
        let has = vec![(super::WM, super::LAYOUT_KEY, Value::from("close:"))];
        let (_, connected) = with_portal(true, has, true, async |portal| {
            portal.until(|_| !portal.held.borrow().is_empty()).await;
            portal.changes(STANDARD, super::KEY, Value::U32(2)).await?;
            portal.until(|shared| shared.get() == Some(Theme::Light)).await;
            portal.release().await?;
            portal.until(|shared| shared.layout.lock().unwrap().is_some()).await;
            portal.changes(STANDARD, super::KEY, Value::U32(1)).await?;
            portal.until(|shared| shared.get() == Some(Theme::Dark)).await;
            Ok(())
        })?;
        assert!(connected, "a session that is followed counts as connected");
        Ok(())
    }
    // The same while `gsettings` answers for the window layout, after every first read of the portal has failed.
    #[test]
    fn a_change_during_the_last_fallback_reads_keeps_the_session() -> Result<(), Box<dyn std::error::Error>> {
        let (began, begun) = async_channel::bounded(1);
        let (prints, printed) = async_channel::bounded(1);
        let fallbacks = move || Fallbacks {
            layout_used: false,
            ask: Box::new(move |_, _| {
                let (began, printed) = (began.clone(), printed.clone());
                Box::pin(async move {
                    let _ = began.try_send(());
                    printed.recv().await.ok()
                })
            }),
            ..used_fallbacks()
        };
        let (_, connected) = with_portal_and(Schemas::Other, Vec::new(), false, fallbacks, async move |portal| {
            let _ = begun.recv().await;
            // Left until the read was done, the change would never show: the read ends only after it.
            portal.changes(STANDARD, super::KEY, Value::U32(2)).await?;
            portal.until(|shared| shared.get() == Some(Theme::Light)).await;
            let _ = prints.try_send("close:".to_owned());
            portal.until(|shared| text(&shared.layout).is_some()).await;
            portal.changes(STANDARD, super::KEY, Value::U32(1)).await?;
            portal.until(|shared| shared.get() == Some(Theme::Dark)).await;
            Ok(())
        })?;
        assert!(connected, "a session that is followed counts as connected");
        Ok(())
    }
    // Each other setting that changes then keeps the session too. One that ended instead gives an error.
    #[test]
    fn any_changed_setting_during_the_last_fallback_reads_keeps_the_session() -> Result<(), Box<dyn std::error::Error>> {
        type Reached = fn(&Portal) -> bool;
        let cases: [(&'static str, &'static str, Value<'static>, Reached); 5] = [
            (super::WM, super::LAYOUT_KEY, Value::from("new:"), |portal| text(&portal.shared.layout).as_deref() == Some("new:")),
            (GNOME, super::ICONS_KEY, Value::from("New"), |portal| text(&portal.shared.icons).as_deref() == Some("New")),
            (STANDARD, super::CONTRAST_KEY, Value::U32(1), |portal| portal.shared.contrast.load(Ordering::Acquire) == 2),
            (GNOME, super::TEXT_SCALE_KEY, Value::F64(1.25), |portal| portal.shared.text_scale.load(Ordering::Acquire) == 1.25f32.to_bits()),
            // Shows as the key's call, since a change has the motion keys read again.
            (STANDARD, MOTION_KEY, Value::U32(1), |portal| !portal.held.borrow().is_empty()),
        ];
        for (namespace, key, value, reached) in cases {
            let (began, begun) = async_channel::bounded(1);
            let (prints, printed) = async_channel::bounded(1);
            // The fallback read that shows its own end: a changed layout stands over the layout's answer.
            let changes_layout = key == super::LAYOUT_KEY;
            let fallbacks = move || Fallbacks {
                layout_used: changes_layout,
                icons_used: !changes_layout,
                ask: Box::new(move |_, _| {
                    let (began, printed) = (began.clone(), printed.clone());
                    Box::pin(async move {
                        let _ = began.try_send(());
                        printed.recv().await.ok()
                    })
                }),
                ..used_fallbacks()
            };
            let (_, connected) = with_portal_and(Schemas::Gnome, Vec::new(), false, fallbacks, async move |portal| {
                let _ = begun.recv().await;
                portal.holds.set(&[MOTION_KEY]);
                portal.changes(namespace, key, value).await?;
                portal.until(|_| reached(portal)).await;
                portal.release().await?;
                let _ = prints.try_send("printed".to_owned());
                portal.until(|shared| text(if changes_layout { &shared.icons } else { &shared.layout }).is_some()).await;
                portal.changes(STANDARD, super::KEY, Value::U32(1)).await?;
                portal.until(|shared| shared.get() == Some(Theme::Dark)).await;
                Ok(())
            })
            .map_err(|error| format!("{key}: {error}"))?;
            assert!(connected, "{key}: a session that is followed counts as connected");
        }
        Ok(())
    }
    // A changed motion key has all of them read again. A layout changed while that read is unanswered comes at once, and the
    // older first answer for the layout does not undo it. A motion key that changes meanwhile has them read once more.
    #[test]
    fn changes_do_not_wait_for_the_motion_keys_to_be_read_again() -> Result<(), Box<dyn std::error::Error>> {
        const ALLOWED: u8 = 1;
        const REDUCED: u8 = 2;
        let motion = |shared: &Shared| shared.motion.load(Ordering::Acquire);
        let has = vec![(STANDARD, super::KEY, Value::U32(1)), (STANDARD, MOTION_KEY, Value::U32(1))];
        let ((during, superseded, layout), _) = with_portal(false, has, false, async move |portal| {
            portal.holds.set(&[MOTION_KEY, super::LAYOUT_KEY]);
            portal.until(|_| portal.held.borrow().len() == 1).await;
            // The first read finds motion allowed, so a later one's answer shows.
            for call in portal.held.take() {
                portal.connection.reply(&call.header(), &Value::U32(0)).await?;
            }
            // The layout is asked for once the theme is out.
            portal.until(|_| portal.held.borrow().len() == 1).await;
            portal.changes(STANDARD, MOTION_KEY, Value::U32(1)).await?;
            portal.until(|_| portal.held.borrow().len() == 2).await;
            portal.changes(STANDARD, MOTION_KEY, Value::U32(1)).await?;
            portal.changes(super::WM, super::LAYOUT_KEY, Value::from("new:")).await?;
            portal.until(|shared| text(&shared.layout).is_some()).await;
            let during = motion(&portal.shared);
            // The motion key's answer is from before the second change, which has it read once more.
            for (call, answer) in portal.held.take().iter().zip([Value::from("old:"), Value::U32(1)]) {
                portal.connection.reply(&call.header(), &answer).await?;
            }
            portal.until(|_| portal.held.borrow().len() == 1).await;
            let superseded = motion(&portal.shared);
            portal.release().await?;
            portal.until(|shared| motion(shared) == REDUCED).await;
            Ok((during, superseded, text(&portal.shared.layout)))
        })?;
        assert_eq!(during, ALLOWED, "the layout comes while the motion key's call is unanswered");
        assert_eq!(superseded, ALLOWED, "an answer from before a later change is dropped");
        assert_eq!(layout.as_deref(), Some("new:"));
        Ok(())
    }
    // The same for the window layout and the icon theme, which are read one after the other.
    #[test]
    fn a_changed_layout_or_icon_theme_stands_over_an_older_answer() -> Result<(), Box<dyn std::error::Error>> {
        let has = || {
            vec![
                (STANDARD, super::KEY, Value::U32(1)),
                (GNOME, CARET_KEY, Value::Bool(true)),
                (GNOME, CARET_TIME_KEY, Value::I32(1846)),
                (super::WM, super::LAYOUT_KEY, Value::from("old:")),
                (GNOME, super::ICONS_KEY, Value::from("Old")),
            ]
        };
        let ((early_icons, layout), _) = with_portal(true, has(), false, async |portal| {
            portal.holds.set(&[super::LAYOUT_KEY]);
            portal.until(|shared| shared.get() == Some(Theme::Dark)).await;
            portal.until(|_| !portal.held.borrow().is_empty()).await;
            portal.changes(super::WM, super::LAYOUT_KEY, Value::from("new:")).await?;
            portal.until(|shared| text(&shared.layout).is_some()).await;
            let early_icons = text(&portal.shared.icons);
            portal.release().await?;
            // The icon theme is asked for once the layout's answer is in.
            portal.until(|shared| text(&shared.icons).is_some()).await;
            Ok((early_icons, text(&portal.shared.layout)))
        })?;
        assert_eq!(early_icons, None, "the change comes while the layout's call is unanswered");
        assert_eq!(layout.as_deref(), Some("new:"));

        // Nothing is read after the icon theme. Its answer has reached the watcher with the first theme change after it,
        // and has been taken with the second.
        let (icons, _) = with_portal(true, has(), false, async |portal| {
            portal.holds.set(&[super::ICONS_KEY]);
            portal.until(|_| !portal.held.borrow().is_empty()).await;
            portal.changes(GNOME, super::ICONS_KEY, Value::from("New")).await?;
            portal.until(|shared| text(&shared.icons).is_some()).await;
            portal.release().await?;
            for (code, theme) in [(2, Theme::Light), (1, Theme::Dark)] {
                portal.changes(STANDARD, super::KEY, Value::U32(code)).await?;
                portal.until(|shared| shared.get() == Some(theme)).await;
            }
            Ok(text(&portal.shared.icons))
        })?;
        assert_eq!(icons.as_deref(), Some("New"));
        Ok(())
    }
    // With no color scheme, the session ends for the next attempt unless a GNOME desktop's portal has the caret's keys.
    #[test]
    fn a_portal_with_nothing_to_follow_ends_the_session() {
        let layout = vec![(super::WM, super::LAYOUT_KEY, Value::from("close:"))];
        let caret_keys = vec![(GNOME, CARET_KEY, Value::Bool(true)), (GNOME, CARET_TIME_KEY, Value::I32(1800))];
        for (gnome, has) in [(true, layout), (false, caret_keys)] {
            let ended = with_portal(gnome, has, false, async |_| std::future::pending::<zbus::Result<()>>().await);
            assert_eq!(ended, Err(zbus::Error::Failure("the session ended".to_owned())), "GNOME: {gnome}");
        }
    }
    // The second output is kept when it comes first, and waited for when it doesn't.
    #[test]
    fn the_first_of_two_reads_never_waits_for_the_second() {
        use futures_lite::future::{block_on, poll_once, ready, yield_now};

        let (first, second) = block_on(super::first_of_two(
            async {
                yield_now().await;
                1
            },
            ready(2),
        ));
        assert_eq!((first, block_on(second)), (1, 2));

        let (send, sent) = async_channel::bounded(1);
        let (first, second) = block_on(poll_once(super::first_of_two(ready(1), async { sent.recv().await.ok() })))
            .expect("the first read completes while the second is still pending");
        let mut second = std::pin::pin!(second);
        assert_eq!((first, block_on(poll_once(second.as_mut()))), (1, None));
        assert!(send.try_send(2).is_ok());
        assert_eq!(block_on(second), Some(2));
    }
    // The settings files are read at the start and again each time the app becomes active.
    #[test]
    fn caret_files_are_read_again_when_the_app_becomes_active() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("craft-caret-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("gtk-4.0"))?;
        let write = |text: &str| std::fs::write(dir.join("gtk-4.0/settings.ini"), text);
        write("[Settings]\ngtk-cursor-blink=false\n")?;

        let (woken, wakes) = std::sync::mpsc::channel();
        let config_home = dir.clone();
        let watcher = Watcher::spawn(
            true,
            move || {
                let _ = woken.send(());
            },
            move |shared| async move { super::follow_caret_files(&shared, &config_home).await },
        )
        .ok_or("worker creation failed")?;
        let wakes = with_deadline(HANG_GUARD, "the first read", move || wakes.recv().map(|()| wakes))?;
        assert_eq!(watcher.caret_blink(), Some(CaretBlink::STEADY));

        watcher.set_active(false);
        write("[Settings]\ngtk-cursor-blink=true\ngtk-cursor-blink-time=1800\n")?;
        watcher.set_active(true);
        with_deadline(HANG_GUARD, "the read on activation", move || wakes.recv())?;
        assert_eq!(watcher.caret_blink(), CaretBlink::from_millis(900, 900));
        drop(watcher);
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
    // The portal's, GNOME's and KDE's keys each decode to reduced or not; malformed values say
    // nothing. Combined, any one asking for reduced motion wins, all answering otherwise is not
    // reduced, and none answering publishes nothing.
    #[test]
    fn motion_answers_combine_any_off_wins() -> Result<(), Box<dyn std::error::Error>> {
        assert_eq!(decode_motion(STANDARD, &Value::U32(1)), Some(true));
        assert_eq!(decode_motion(STANDARD, &Value::U32(0)), Some(false));
        assert_eq!(decode_motion(STANDARD, &Value::U32(2)), Some(false), "a value not defined yet is no preference");
        assert_eq!(decode_motion(GNOME, &Value::Bool(false)), Some(true), "GNOME's switch is inverted");
        assert_eq!(decode_motion(GNOME, &Value::Bool(true)), Some(false));
        assert_eq!(decode_motion(KDE, &Value::F64(0.0)), Some(true), "KDE's factor 0 makes animations instant");
        assert_eq!(decode_motion(KDE, &Value::F64(0.5)), Some(false));
        assert_eq!(decode_motion(KDE, &Value::from("0")), Some(true));
        for malformed in [Value::F64(f64::NAN), Value::F64(f64::INFINITY), Value::from("fast"), Value::Bool(false)] {
            assert_eq!(decode_motion(KDE, &malformed), None, "{malformed:?} is malformed");
        }
        assert_eq!(decode_motion(STANDARD, &Value::Bool(true)), None);
        assert_eq!(decode_motion(GNOME, &Value::U32(0)), None);

        let (send, sent) = std::sync::mpsc::channel();
        let watcher = Watcher::spawn(
            false,
            || {},
            move |shared| async move {
                let _ = send.send(shared);
            },
        )
        .ok_or("worker creation failed")?;
        let shared = with_deadline(HANG_GUARD, "the source's shared state", move || sent.recv())?;
        let mut answers = Answers::default();
        answers.apply(&shared, KDE, "SingleClick", &Value::F64(0.0));
        answers.apply(&shared, KDE, KDE_MOTION_KEY, &Value::from("fast"));
        assert_eq!(watcher.reduced_motion(), None, "no key answered, so nothing is published");

        let keys = [
            (STANDARD, MOTION_KEY, Value::U32(1), Value::U32(0)),
            (GNOME, ANIMATIONS_KEY, Value::Bool(false), Value::Bool(true)),
            (KDE, KDE_MOTION_KEY, Value::F64(0.0), Value::F64(1.0)),
        ];
        for (namespace, key, _, not_reduced) in &keys {
            answers.apply(&shared, namespace, key, not_reduced);
        }
        assert_eq!(watcher.reduced_motion(), Some(false), "every key answering 'not reduced' is not reduced");
        for (namespace, key, reduced, not_reduced) in &keys {
            answers.apply(&shared, namespace, key, reduced);
            assert_eq!(watcher.reduced_motion(), Some(true), "{namespace} {key} alone asking for reduced motion wins");
            answers.apply(&shared, namespace, key, not_reduced);
            assert_eq!(watcher.reduced_motion(), Some(false), "{namespace} {key} back to 'not reduced'");
        }
        Ok(())
    }
    #[test]
    fn gnome_light_setting_reads_as_light_and_zero_is_no_preference_elsewhere() {
        assert_eq!(decode(GNOME, &Value::from("default"), true), Some(Some(Theme::Light)));
        // A GNOME schema installed on another desktop doesn't make that desktop light.
        assert_eq!(decode(GNOME, &Value::from("default"), false), Some(None));
        assert_eq!(decode(GNOME, &Value::from("prefer-dark"), false), Some(Some(Theme::Dark)));
        assert_eq!(decode(GNOME, &Value::from("prefer-light"), false), Some(Some(Theme::Light)));
        assert_eq!(decode(STANDARD, &Value::U32(0), true), Some(Some(Theme::Light)));
        assert_eq!(decode(STANDARD, &Value::U32(0), false), Some(None));
        for gnome in [true, false] {
            assert_eq!(decode(STANDARD, &Value::U32(1), gnome), Some(Some(Theme::Dark)));
            assert_eq!(decode(STANDARD, &Value::U32(2), gnome), Some(Some(Theme::Light)));
        }
        let gnome = |pairs: &[(&str, &str)]| {
            let pairs: Vec<(String, String)> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
            is_gnome_session(&move |k| pairs.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone()))
        };
        assert!(gnome(&[("XDG_CURRENT_DESKTOP", "ubuntu:GNOME")]));
        assert!(gnome(&[("XDG_CURRENT_DESKTOP", "Budgie:GNOME")]));
        assert!(gnome(&[("XDG_CURRENT_DESKTOP", "GNOME-Flashback:GNOME")]));
        assert!(gnome(&[("XDG_CURRENT_DESKTOP", " "), ("XDG_SESSION_DESKTOP", "gnome")]));
        assert!(gnome(&[("GNOME_DESKTOP_SESSION_ID", "x")]));
        assert!(!gnome(&[("XDG_CURRENT_DESKTOP", "KDE")]));
        assert!(!gnome(&[("XDG_CURRENT_DESKTOP", "X-Cinnamon"), ("GNOME_DESKTOP_SESSION_ID", "x")]));
        assert!(!gnome(&[("KDE_FULL_SESSION", "true"), ("GNOME_DESKTOP_SESSION_ID", "x")]));
        assert!(!gnome(&[("XDG_CURRENT_DESKTOP", "i3:GNOME-Flashback")]));
        assert!(!gnome(&[("SWAYSOCK", "/run/sway.sock"), ("XDG_CURRENT_DESKTOP", "GNOME")]));
        assert!(!gnome(&[]));
    }
    // A desktop's text scale is applied only when it is a usable factor: Large Text's 1.25 and the
    // ends of the range are, while a factor that isn't finite or lies outside 0.5..=3.0 is no
    // scaling (not a clamped one), and text `gsettings` prints that isn't a number is no answer.
    #[test]
    fn gnome_text_scaling_factor_reads_in_range_or_not_at_all() {
        use super::{decode_text_scale, gsettings_text_scale, text_scale_reply};
        for (text, scale) in [("1.25\n", 1.25), ("1.0", 1.0), ("0.5", 0.5), ("3.0", 3.0)] {
            assert_eq!(gsettings_text_scale(text), Some(Some(scale)), "{text}");
            assert_eq!(decode_text_scale(&Value::F64(f64::from(scale))), Some(Some(scale)), "{text}");
        }
        for out_of_range in ["nan", "inf", "-2", "0", "0.49", "3.01", "100"] {
            assert_eq!(gsettings_text_scale(out_of_range), Some(None), "{out_of_range}");
        }
        for not_a_number in ["", "uint32 0", "'1.25'", "1,25"] {
            assert_eq!(gsettings_text_scale(not_a_number), None, "{not_a_number}");
        }
        // The portal answers a double; any other type is malformed. The legacy `Read` wraps it once more.
        assert_eq!(decode_text_scale(&Value::U32(1)), None);
        assert_eq!(decode_text_scale(&Value::from("1.25")), None);
        assert_eq!(text_scale_reply(&Value::Value(Box::new(Value::F64(1.5))), true), Some(Some(1.5)));
        assert_eq!(text_scale_reply(&Value::F64(1.5), true), None);
    }
    #[test]
    fn the_generation_rises_once_per_appearance_change_and_never_for_the_layout() -> Result<(), Box<dyn std::error::Error>> {
        use crate::appearance::{Contrast, SystemReader};
        let (done, finished) = std::sync::mpsc::channel();
        let watcher = Watcher::spawn(
            false,
            || {},
            move |shared| async move {
                shared.publish(Some(Theme::Dark));
                shared.publish(Some(Theme::Dark));
                shared.publish_contrast(Contrast::High);
                shared.publish_contrast(Contrast::High);
                shared.publish_motion(true);
                shared.publish_text_scale(Some(1.25));
                shared.publish_text_scale(Some(1.25));
                shared.publish_layout("appmenu:close".to_owned());
                let _ = done.send(());
            },
        )
        .ok_or("worker creation failed")?;
        with_deadline(HANG_GUARD, "the source's publishing", move || finished.recv())?;
        assert_eq!(watcher.generation(), 4, "theme, contrast, motion and text scale each changed once");
        assert_eq!((watcher.current(), watcher.contrast()), (Some(Theme::Dark), Some(Contrast::High)));
        assert_eq!(watcher.text_scale(), Some(1.25));

        let reader = SystemReader::unwatched();
        let before = reader.generation();
        reader.report_theme(Theme::Dark);
        reader.report_theme(Theme::Dark);
        assert_eq!(reader.generation(), before + 1, "a repeated report is no change");
        assert_eq!(reader.read().theme, Some(Theme::Dark));
        Ok(())
    }
    #[test]
    fn drop_does_not_wait_for_a_synchronously_blocked_source() -> Result<(), Box<dyn std::error::Error>> {
        let (started, ready) = std::sync::mpsc::channel();
        let (release, blocked) = std::sync::mpsc::channel();
        let (exited, exit) = std::sync::mpsc::channel();
        struct Release(Option<std::sync::mpsc::Sender<()>>);
        impl Drop for Release {
            fn drop(&mut self) {
                if let Some(release) = self.0.take() {
                    let _ = release.send(());
                }
            }
        }
        // Declared before the watcher: every error/unwind releases the synchronous poll.
        let release = Release(Some(release));
        let watcher = Watcher::spawn(
            false,
            || {},
            move |_| async move {
                let _ = started.send(());
                let _ = blocked.recv();
                let _ = exited.send(());
            },
        )
        .ok_or("worker creation failed")?;
        with_deadline(HANG_GUARD, "the source's start", move || ready.recv())?;
        let (dropped, drop_result) = std::sync::mpsc::channel();
        let dropper = std::thread::spawn(move || {
            drop(watcher);
            let _ = dropped.send(());
        });
        // The source stays blocked until `release` drops, so a drop that waits for it never returns
        // and the hang guard fails the test; unwinding from that failure drops `release`.
        let returned = with_deadline(HANG_GUARD, "the watcher drop while its source is blocked", move || drop_result.recv());
        drop(release);
        with_deadline(HANG_GUARD, "the released source's exit", move || exit.recv())?;
        assert!(dropper.join().is_ok(), "watcher drop panicked");
        assert!(returned.is_ok(), "watcher drop waited for a blocked synchronous poll");
        Ok(())
    }
}
