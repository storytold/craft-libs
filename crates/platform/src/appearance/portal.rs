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
const NOT_FOUND: &str = "org.freedesktop.portal.Error.NotFound";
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
const TIMEOUT: Duration = Duration::from_secs(2);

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
    /// Takes the value the portal says `key` changed to.
    fn changed(&self, shared: &Shared, key: &str, value: &Value<'_>) {
        let mut change = Caret::default();
        change.apply(key, value);
        self.portal.set(change.or(self.portal.get()));
        self.learn(change, self.tick());
        self.publish(shared);
    }
    /// Replaces the portal answers and fills in missing keys.
    async fn answered(&self, shared: &Shared, caret: Caret, gsettings: impl AsyncFn() -> Caret) {
        self.asked.set(true);
        self.portal.set(caret);
        self.learn(caret, self.tick());
        self.fill(shared, gsettings).await;
    }
    /// Clears session answers and reads the fallback if the first attempt ends without answers. A fallback read still
    /// running keeps counting, except for a key the session answered after that read began.
    async fn ended(&self, shared: &Shared, gsettings: impl AsyncFn() -> Caret) {
        self.portal.set(Caret::default());
        if !self.asked.replace(true) {
            self.fill(shared, gsettings).await;
        }
    }
    /// Reads the fallback for missing keys after the first portal attempt.
    async fn fill(&self, shared: &Shared, gsettings: impl AsyncFn() -> Caret) {
        let portal = self.portal.get();
        if self.asked.get() && (portal.blink.is_none() || portal.cycle.is_none()) {
            let started = self.tick();
            let answer = gsettings().await;
            self.learn(answer.missing_from(self.portal.get()), started);
        }
        self.publish(shared);
    }
    /// `gsettings` sends no changes, so what it fills in is asked for again each time the app becomes active.
    async fn follow_activation(&self, shared: &Shared, gsettings: impl AsyncFn() -> Caret) {
        while shared.activated.1.recv().await.is_ok() {
            self.fill(shared, &gsettings).await;
        }
    }
}
/// Contrast, motion and text size as each source last gave them; `None` is no answer.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Known {
    portal_contrast: Option<Contrast>,
    motion: Option<bool>,
    gnome_motion: Option<bool>,
    kde_motion: Option<bool>,
    portal_text_scale: Option<Option<f32>>,
    /// GNOME's key as a Cinnamon portal passes it on, after the desktop's own.
    gnome_text_scale: Option<Option<f32>>,
    /// The desktop's own schemas, where the portal asked for no more contrast.
    desktop_contrast: Option<Contrast>,
    desktop_motion: Option<bool>,
    desktop_text_scale: Option<Option<f32>>,
}
impl Known {
    /// The portal asking for more contrast wins; otherwise the desktop's own answer, then the portal's.
    fn contrast(&self) -> Option<Contrast> {
        if self.portal_contrast == Some(Contrast::High) { self.portal_contrast } else { self.desktop_contrast.or(self.portal_contrast) }
    }
    /// The motion keys as one: any asking for reduced motion wins, then any answering at
    /// all; `None` when none answers.
    fn reduced_motion(&self) -> Option<bool> {
        let answers = [self.motion, self.gnome_motion, self.kde_motion, self.desktop_motion];
        if answers.contains(&Some(true)) { Some(true) } else { answers.into_iter().flatten().next() }
    }
    fn text_scale(&self) -> Option<Option<f32>> {
        self.portal_text_scale.or(self.desktop_text_scale).or(self.gnome_text_scale)
    }
    /// Publishes the portal's answers that no answer of the desktop's own schemas changes: more contrast, reduced motion
    /// and its text size.
    fn publish_final(&self, shared: &Shared) {
        if self.portal_contrast == Some(Contrast::High) {
            shared.publish_contrast(Contrast::High);
        }
        if self.reduced_motion() == Some(true) {
            shared.publish_motion(true);
        }
        if let Some(scale) = self.portal_text_scale {
            shared.publish_text_scale(scale);
        }
    }
}
/// The settings the portal leaves to the desktop's own schemas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Left {
    contrast: bool,
    motion: bool,
    text_scale: bool,
}
/// What `gsettings get schema key` prints, or `None`.
type Ask = Box<dyn Fn(&'static str, &'static str) -> Pin<Box<dyn Future<Output = Option<String>>>>>;
/// The current portal session's contrast, motion and text size, and the desktop's own schemas' (`Schemas`). The schemas
/// send no changes, so they are read at the start and again after each message of `Shared::schemas_due`.
struct DesktopSettings {
    schemas: Schemas,
    ask: Ask,
    /// Whether the first portal attempt has got as far as the schemas.
    started: Cell<bool>,
    known: Cell<Known>,
    /// Which settings a read of the schemas was taken for, with or without an answer, since the portal last answered them
    /// itself and, for the contrast, since the portal's last changed.
    asked: Cell<Left>,
    /// The tick of the portal's last change or of the start of the read taken last, whichever is later.
    taken_at: Cell<u64>,
    clock: Cell<u64>,
}
impl DesktopSettings {
    fn new(schemas: Schemas, ask: Ask) -> Self {
        Self {
            schemas,
            ask,
            started: Cell::default(),
            known: Cell::default(),
            asked: Cell::default(),
            taken_at: Cell::default(),
            clock: Cell::default(),
        }
    }
    /// The next tick, later than every one before it.
    fn tick(&self) -> u64 {
        let tick = self.clock.get().wrapping_add(1);
        self.clock.set(tick);
        tick
    }
    /// What the portal's answers in `known` leave to the schemas.
    fn left(&self, known: &Known) -> Left {
        Left {
            contrast: known.portal_contrast != Some(Contrast::High),
            motion: self.schemas == Schemas::Cinnamon || known.gnome_motion.is_none(),
            text_scale: known.portal_text_scale.is_none(),
        }
    }
    /// Stores `known` without the schemas' answers that the portal's replace, so none grows old there.
    fn set(&self, mut known: Known) {
        let (left, mut asked) = (self.left(&known), self.asked.get());
        if !left.contrast {
            (known.desktop_contrast, asked.contrast) = (None, false);
        }
        if !left.motion {
            (known.desktop_motion, asked.motion) = (None, false);
        }
        if !left.text_scale {
            (known.desktop_text_scale, asked.text_scale) = (None, false);
        }
        self.known.set(known);
        self.asked.set(asked);
    }
    /// Takes the first reads of a portal session. With `None`, no portal answered, and what one said earlier stands. Asks
    /// the schemas when they are left a setting they were not asked for yet, or when the portal says something else than
    /// before, so a session that ends and starts over with the same answers does not ask again each time.
    async fn begin(&self, portal: Option<Known>) {
        let before = self.known.get();
        let Known { desktop_contrast, desktop_motion, desktop_text_scale, .. } = before;
        let known = Known { desktop_contrast, desktop_motion, desktop_text_scale, ..portal.unwrap_or(before) };
        if known != before {
            // A read still running may have seen the older settings.
            self.taken_at.set(self.tick());
        }
        if known.portal_contrast != before.portal_contrast {
            self.asked.set(Left { contrast: false, ..self.asked.get() });
        }
        self.set(known);
        self.started.set(true);
        let (left, asked) = (self.left(&known), self.asked.get());
        if known != before || (left.contrast && !asked.contrast) || (left.motion && !asked.motion) || (left.text_scale && !asked.text_scale) {
            self.read().await;
        }
    }
    /// Asks the schemas when the first attempt ended before `begin`. A session's answers stay until the next one's.
    async fn ended(&self, shared: &Shared) {
        if !self.started.replace(true) {
            self.read().await;
            self.publish(shared);
        }
    }
    /// Asks the schemas for what the portal leaves to them. The answers are dropped when the portal changed its own or a
    /// later read was taken meanwhile. A key without an answer keeps its last one, except a contrast from before the
    /// portal's last change.
    async fn read(&self) {
        if self.schemas == Schemas::Other {
            return;
        }
        let began = self.tick();
        let left = self.left(&self.known.get());
        let contrast = async {
            if !left.contrast {
                return None;
            }
            desktop::high_contrast(self.schemas, &self.ask).await.map(|high| if high { Contrast::High } else { Contrast::Standard })
        };
        let motion = async {
            if !left.motion {
                return None;
            }
            desktop::reduced_motion(self.schemas, &self.ask).await
        };
        let text_scale = async {
            if !left.text_scale {
                return None;
            }
            gsettings_text_scale(&(self.ask)(self.schemas.text_scale_schema()?, TEXT_SCALE_KEY).await?)
        };
        let (contrast, (motion, text_scale)) = zip(contrast, zip(motion, text_scale)).await;
        if self.taken_at.get() > began {
            return;
        }
        self.taken_at.set(began);
        let asked = self.asked.get();
        self.asked.set(Left {
            contrast: asked.contrast || left.contrast,
            motion: asked.motion || left.motion,
            text_scale: asked.text_scale || left.text_scale,
        });
        let mut known = self.known.get();
        if !asked.contrast || contrast.is_some() {
            known.desktop_contrast = contrast;
        }
        known.desktop_motion = motion.or(known.desktop_motion);
        known.desktop_text_scale = text_scale.or(known.desktop_text_scale);
        self.set(known);
    }
    /// Reads the schemas again after each message of `Shared::schemas_due`, once the first portal attempt has asked them.
    async fn follow(&self, shared: &Shared) {
        while shared.schemas_due.1.recv().await.is_ok() {
            if self.started.get() {
                self.read().await;
                self.publish(shared);
            }
        }
    }
    /// Takes the contrast the portal changed to.
    fn contrast_changed(&self, shared: &Shared, contrast: Contrast) {
        self.asked.set(Left { contrast: false, ..self.asked.get() });
        self.portal_changed(shared, |known| known.portal_contrast = Some(contrast));
    }
    /// Takes a change of the portal's, publishes it, and has the schemas read again.
    fn portal_changed(&self, shared: &Shared, change: impl FnOnce(&mut Known)) {
        let mut known = self.known.get();
        change(&mut known);
        self.set(known);
        self.taken_at.set(self.tick());
        self.publish(shared);
        // A full channel already holds a message for a read that has not begun.
        let _ = shared.schemas_due.0.try_send(());
    }
    /// Publishes each setting that has an answer, and that the contrast has none any more. A contrast left to the schemas
    /// waits until a read of theirs is taken.
    fn publish(&self, shared: &Shared) {
        let known = self.known.get();
        let waits = self.schemas != Schemas::Other && self.left(&known).contrast && !self.asked.get().contrast;
        if !waits {
            match known.contrast() {
                Some(contrast) => shared.publish_contrast(contrast),
                None => shared.publish_code(&shared.contrast, 0),
            }
        }
        if let Some(reduced) = known.reduced_motion() {
            shared.publish_motion(reduced);
        }
        if let Some(scale) = known.text_scale() {
            shared.publish_text_scale(scale);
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
    read_or_missing(connection, namespace, key, answer).await.flatten()
}
/// `Some(None)` when the portal says it has no such key; `None` when the read failed or its answer is malformed.
async fn read_or_missing<T>(
    connection: &zbus::Connection,
    namespace: &str,
    key: &str,
    answer: impl Fn(&Value<'_>, bool) -> Option<T>,
) -> Option<Option<T>> {
    let mut missing = None;
    for (method, legacy) in [("ReadOne", false), ("Read", true)] {
        match bounded(connection.call_method(Some(DEST), PATH, Some(IFACE), method, &(namespace, key))).await {
            Some(Ok(message)) => {
                if let Ok(value) = message.body().deserialize::<OwnedValue>()
                    && let Some(answer) = answer(&value, legacy)
                {
                    return Some(Some(answer));
                }
            }
            Some(Err(zbus::Error::MethodError(name, ..))) if name.as_str() == NOT_FOUND => missing = Some(None),
            _ => {}
        }
    }
    missing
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
/// The one-shot reads used when the portal can't answer, each at most once per watcher: the
/// `gsettings` reads and the `PATH` they search, and the motion settings files under the config
/// folder.
pub(super) struct Fallbacks {
    theme_used: bool,
    layout_used: bool,
    icons_used: bool,
    motion_used: bool,
    path: Option<std::ffi::OsString>,
    config_home: Option<PathBuf>,
    /// A Flatpak (it names itself in `/.flatpak-info`): `gsettings` runs on the host, where the desktop's settings
    /// are; the portal is asked from inside, as it is meant to be.
    sandboxed: bool,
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
            path: std::env::var_os("PATH"),
            config_home: config_home(),
            sandboxed: sandboxed(),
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
    async fn get(&self, schema: &str, key: &str) -> Option<String> {
        gsettings(self.path.as_deref(), self.sandboxed, schema, key).await
    }
    async fn theme(&mut self, shared: &Shared) {
        if std::mem::replace(&mut self.theme_used, true) {
            return;
        }
        if let Some(text) = self.get(GNOME, KEY).await
            && let Some(answer) = decode(GNOME, &Value::from(text.as_str()), shared.gnome)
        {
            shared.publish(answer);
        }
    }
    async fn icons(&mut self, shared: &Shared) {
        if std::mem::replace(&mut self.icons_used, true) {
            return;
        }
        if let Some(text) = self.get(GNOME, ICONS_KEY).await
            && let Some(answer) = decode_icons(&Value::from(text.as_str()))
        {
            shared.publish_icons(answer);
        }
    }
    async fn layout(&mut self, shared: &Shared) {
        if std::mem::replace(&mut self.layout_used, true) {
            return;
        }
        if let Some(text) = self.get(WM, LAYOUT_KEY).await
            && let Some(answer) = decode_layout(&Value::from(text.as_str()))
        {
            shared.publish_layout(answer);
        }
    }
}
/// Asks this system's `gsettings`.
fn ask_gsettings() -> Ask {
    let (path, sandboxed) = (std::env::var_os("PATH"), sandboxed());
    Box::new(move |schema, key| {
        let path = path.clone();
        Box::pin(async move { gsettings(path.as_deref(), sandboxed, schema, key).await })
    })
}
pub(super) async fn watch(shared: Arc<Shared>) {
    let gnome_caret = GnomeCaret::default();
    let desktop = DesktopSettings::new(shared.schemas, ask_gsettings());
    let caret = async {
        if let Some(schema) = caret_schema(&shared) {
            gnome_caret.follow_activation(&shared, || gsettings_caret(schema)).await;
        } else if let Some(config_home) = config_home() {
            follow_caret_files(&shared, &config_home).await;
        }
    };
    zip(zip(caret, desktop.follow(&shared)), watch_portal(&shared, &gnome_caret, &desktop)).await;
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
async fn watch_portal(shared: &Shared, gnome_caret: &GnomeCaret, desktop: &DesktopSettings) {
    let mut retry = Duration::from_secs(5);
    let mut fallbacks = Fallbacks::from_env();
    loop {
        let mut connected = false;
        let _ = session(shared, gnome_caret, desktop, &mut fallbacks, &mut connected).await;
        desktop.ended(shared).await;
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
async fn session(
    shared: &Shared,
    gnome_caret: &GnomeCaret,
    desktop: &DesktopSettings,
    fallbacks: &mut Fallbacks,
    connected: &mut bool,
) -> Option<()> {
    let connection = match zbus::connection::Builder::session() {
        Ok(builder) => bounded(builder.method_timeout(TIMEOUT).build()).await.and_then(Result::ok),
        Err(_) => None,
    };
    let Some(connection) = connection else {
        // Contrast, motion and text size first: `wait_first` settles with the theme.
        desktop.begin(None).await;
        publish_first_reads(shared, fallbacks, desktop);
        fallbacks.theme(shared).await;
        fallbacks.layout(shared).await;
        fallbacks.icons(shared).await;
        return None;
    };
    watch_connection(shared, gnome_caret, desktop, fallbacks, connected, connection).await
}
enum Event {
    Setting(zbus::Result<zbus::Message>),
    Owner(zbus::Result<zbus::Message>),
}
/// The latest valid answer from each source of a setting that combines several namespaces.
#[derive(Default)]
struct Answers<'a> {
    standard: Option<Option<Theme>>,
    gnome: Option<Option<Theme>>,
    /// Where changes of contrast, motion and text size go; `None` ignores them.
    desktop: Option<&'a DesktopSettings>,
    /// Where changes of the caret keys of `caret_schema` go; `None` ignores them.
    gnome_caret: Option<&'a GnomeCaret>,
}
impl Answers<'_> {
    /// Apply one `SettingChanged`; malformed values and other settings change nothing.
    fn apply(&mut self, shared: &Shared, namespace: &str, key: &str, value: &Value<'_>) {
        match (namespace, key) {
            (WM, LAYOUT_KEY) => {
                if let Some(layout) = decode_layout(value) {
                    shared.publish_layout(layout);
                }
            }
            (GNOME, ICONS_KEY) => {
                if let Some(icons) = decode_icons(value) {
                    shared.publish_icons(icons);
                }
            }
            (STANDARD, CONTRAST_KEY) => {
                if let (Some(desktop), Some(contrast)) = (self.desktop, decode_contrast(namespace, value)) {
                    desktop.contrast_changed(shared, contrast);
                }
            }
            (_, TEXT_SCALE_KEY) if shared.schemas.text_scale_schema() == Some(namespace) => {
                if let (Some(desktop), Some(scale)) = (self.desktop, decode_text_scale(value)) {
                    desktop.portal_changed(shared, |known| known.portal_text_scale = Some(scale));
                }
            }
            (_, CARET_KEY | CARET_TIME_KEY) if caret_schema(shared) == Some(namespace) => {
                if let Some(gnome_caret) = self.gnome_caret {
                    gnome_caret.changed(shared, key, value);
                }
            }
            (STANDARD, MOTION_KEY) | (GNOME, ANIMATIONS_KEY) | (KDE, KDE_MOTION_KEY) => {
                let (Some(desktop), Some(reduced)) = (self.desktop, decode_motion(namespace, value)) else { return };
                desktop.portal_changed(shared, |known| match namespace {
                    STANDARD => known.motion = Some(reduced),
                    GNOME => known.gnome_motion = Some(reduced),
                    _ => known.kde_motion = Some(reduced),
                });
            }
            (STANDARD | GNOME, KEY) => {
                let Some(answer) = decode(namespace, value, shared.gnome) else { return };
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
async fn read_caret(connection: &zbus::Connection, schema: Option<&'static str>) -> Caret {
    let Some(schema) = schema else {
        return Caret::default();
    };
    let read = |key: &'static str| read_with(connection, schema, key, move |value, legacy| Caret::reply(key, value, legacy));
    let (blink, cycle) = zip(read(CARET_KEY), read(CARET_TIME_KEY)).await;
    Caret { blink: blink.and_then(|caret| caret.blink), cycle: cycle.and_then(|caret| caret.cycle) }
}
/// Publishes the contrast, motion and text scale of the first reads.
fn publish_first_reads(shared: &Shared, fallbacks: &mut Fallbacks, desktop: &DesktopSettings) {
    desktop.publish(shared);
    // A portal that knows none of the keys (a bare window manager's) leaves the files to answer.
    if desktop.known.get().reduced_motion().is_none() {
        fallbacks.motion(shared);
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
async fn watch_connection(
    shared: &Shared,
    gnome_caret: &GnomeCaret,
    desktop: &DesktopSettings,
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
            zip(read_or_missing(&connection, STANDARD, CONTRAST_KEY, contrast_reply), read_motion(&connection)),
        ),
        read_text_scale(&connection, shared.schemas),
    );
    // The caret is asked for at the same time, so a portal slow to start answers both or neither, but
    // the theme never waits for it.
    let ((((standard, gnome), (contrast, (motion, gnome_motion, kde_motion))), (portal_text_scale, gnome_text_scale)), caret) =
        first_of_two(reads, read_caret(&connection, caret_schema(shared))).await;
    let mut answers = Answers { standard, gnome, desktop: Some(desktop), gnome_caret: Some(gnome_caret) };
    let portal_contrast = contrast.flatten();
    let mut portal = Known { portal_contrast, motion, gnome_motion, kde_motion, portal_text_scale, gnome_text_scale, ..Known::default() };
    let earlier = desktop.known.get();
    // The bus is there without the portal too, and then every read fails.
    let answered = combined(standard, gnome).is_some() || portal != Known::default();
    if contrast.is_none() {
        // A read that failed does not say that the key is gone, so what the portal said earlier stands.
        portal.portal_contrast = earlier.portal_contrast;
    }
    portal.publish_final(shared);
    // With no answer but that the contrast key is missing, only the earlier contrast goes.
    let first = if answered { portal } else { Known { portal_contrast: portal.portal_contrast, ..earlier } };
    // The desktop's own schemas answer before the theme settles `wait_first`, so the first frame has them too. The
    // caret's reads go on beside them.
    let ((), caret) = first_of_two(desktop.begin(Some(first)), caret).await;
    publish_first_reads(shared, fallbacks, desktop);
    let caret = read_rest(shared, fallbacks, &connection, combined(standard, gnome), caret).await?;
    *connected = true;
    if !answered {
        // The caret's keys show that the portal is there, so it has none of the others and an earlier portal's go.
        desktop.begin(Some(portal)).await;
        publish_first_reads(shared, fallbacks, desktop);
    }
    if let Some(schema) = caret_schema(shared) {
        gnome_caret.answered(shared, caret, || gsettings_caret(schema)).await;
    }
    follow(shared, &connection, desktop, &mut settings, &mut owners, &mut answers).await
}
/// Publishes the theme, reads what is left and gives the caret's answers; `None` when the portal has neither a color
/// scheme nor the caret's keys, so there is nothing to follow. `caret` is always polled beside the other reads: left
/// alone, its timeout could pass with the answer already there.
async fn read_rest(
    shared: &Shared,
    fallbacks: &mut Fallbacks,
    connection: &zbus::Connection,
    theme: Option<Option<Theme>>,
    caret: impl Future<Output = Caret>,
) -> Option<Caret> {
    if let Some(theme) = theme {
        shared.publish(theme);
        return Some(zip(read_after_theme(shared, fallbacks, connection), caret).await.1);
    }
    let settle = async {
        fallbacks.theme(shared).await;
        // No theme comes from this read, so `wait_first` must not wait for the caret.
        shared.settle();
    };
    let caret = zip(settle, caret).await.1;
    if caret.answered() {
        read_after_theme(shared, fallbacks, connection).await;
        return Some(caret);
    }
    fallbacks.layout(shared).await;
    fallbacks.icons(shared).await;
    None
}
/// Reads the settings `wait_first` never waits for, once it is settled: the window layout and the icon theme.
async fn read_after_theme(shared: &Shared, fallbacks: &mut Fallbacks, connection: &zbus::Connection) {
    match read_with(connection, WM, LAYOUT_KEY, layout_reply).await {
        Some(layout) => shared.publish_layout(layout),
        None => fallbacks.layout(shared).await,
    }
    match read_with(connection, GNOME, ICONS_KEY, icons_reply).await {
        Some(icons) => shared.publish_icons(icons),
        None => fallbacks.icons(shared).await,
    }
}
/// Follows the settings after the first read until the portal's owner goes away or a stream ends.
async fn follow(
    shared: &Shared,
    connection: &zbus::Connection,
    desktop: &DesktopSettings,
    settings: &mut [zbus::MessageStream],
    owners: &mut zbus::MessageStream,
    answers: &mut Answers<'_>,
) -> Option<()> {
    loop {
        let message = match next_event(settings, owners).await? {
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
                // rather than kept at what they last said; one answer is published per change.
                let reads = read_motion(connection).await;
                desktop.portal_changed(shared, |known| (known.motion, known.gnome_motion, known.kde_motion) = reads);
            } else {
                answers.apply(shared, &namespace, &key, &value);
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::{
        ANIMATIONS_KEY, Answers, Ask, CARET_KEY, CARET_TIME_KEY, CONTRAST_KEY, Caret, DesktopSettings, GNOME, GnomeCaret, KDE, KDE_MOTION_KEY, Known,
        MOTION_KEY, STANDARD, Schemas, decode, decode_motion,
    };
    use crate::appearance::is_gnome_session;
    use crate::appearance::{CaretBlink, Contrast, Shared, Theme, Watcher};
    use craft_testkit::deadline::with_deadline;
    use std::cell::Cell;
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    };
    use std::time::Duration;
    // Production LoopCraft read the portal's contrast only when it asked for more (c4e01b3): its "no preference" leaves
    // the answer to the desktop's own schemas (Cinnamon's theme, GNOME's switch), which answer only through `gsettings`.
    #[test]
    fn the_portal_asking_for_more_contrast_wins_and_otherwise_the_desktop_answers() {
        use Contrast::{High, Standard};
        let of = |portal_contrast, desktop_contrast| Known { portal_contrast, desktop_contrast, ..Known::default() }.contrast();
        assert_eq!(of(Some(High), Some(Standard)), Some(High));
        assert_eq!(of(Some(Standard), Some(High)), Some(High));
        assert_eq!(of(None, Some(High)), Some(High));
        assert_eq!(of(Some(Standard), None), Some(Standard));
        assert_eq!(of(None, None), None);
    }
    const GNOME_SWITCH: (&str, &str) = ("org.gnome.desktop.a11y.interface", "high-contrast");
    const GNOME_MOTION: (&str, &str) = (GNOME, ANIMATIONS_KEY);
    const GNOME_TEXT: (&str, &str) = (GNOME, super::TEXT_SCALE_KEY);
    const CINNAMON_THEME: (&str, &str) = ("org.cinnamon.desktop.interface", "gtk-theme");
    /// What a pretend `gsettings` prints for each schema and key, and which it was asked for.
    #[derive(Clone, Default)]
    struct Schema(Arc<Mutex<Printed>>);
    #[derive(Default)]
    struct Printed {
        says: std::collections::HashMap<(&'static str, &'static str), &'static str>,
        /// The key whose read never ends, and where to say that it began.
        hangs: Option<((&'static str, &'static str), async_channel::Sender<()>)>,
        asked: Vec<(&'static str, &'static str)>,
    }
    impl Schema {
        fn says(&self, key: (&'static str, &'static str), text: &'static str) {
            self.0.lock().unwrap().says.insert(key, text);
        }
        /// `gsettings` fails for `key` from now on.
        fn fails(&self, key: (&'static str, &'static str)) {
            self.0.lock().unwrap().says.remove(&key);
        }
        /// `gsettings` never answers for `key` from now on. Gives a message when it is asked.
        fn hangs(&self, key: (&'static str, &'static str)) -> async_channel::Receiver<()> {
            let (began, begins) = async_channel::unbounded();
            self.0.lock().unwrap().hangs = Some((key, began));
            begins
        }
        /// The keys asked for since the last call, sorted.
        fn asked(&self) -> Vec<(&'static str, &'static str)> {
            let mut asked = std::mem::take(&mut self.0.lock().unwrap().asked);
            asked.sort_unstable();
            asked
        }
        fn ask(&self) -> Ask {
            let printed = Arc::clone(&self.0);
            Box::new(move |schema, key| {
                let mut printed = printed.lock().unwrap();
                printed.asked.push((schema, key));
                if let Some((hung, began)) = &printed.hangs
                    && *hung == (schema, key)
                {
                    let _ = began.try_send(());
                    return Box::pin(std::future::pending::<Option<String>>());
                }
                Box::pin(std::future::ready(printed.says.get(&(schema, key)).map(ToString::to_string)))
            })
        }
    }
    /// The published contrast: 0 unknown, 1 standard, 2 high.
    fn contrast(shared: &Shared) -> u8 {
        shared.contrast.load(Ordering::Acquire)
    }
    /// Runs `desktop.follow` until it waits for the next message.
    fn follow_now(desktop: &DesktopSettings, shared: &Shared) {
        use futures_lite::future::{block_on, poll_once};
        assert_eq!(block_on(poll_once(desktop.follow(shared))), None);
    }
    // The schemas send no changes, so a theme or switch changed while the app was in the background is seen when the app
    // becomes active again.
    #[test]
    fn the_desktops_own_contrast_is_read_again_when_the_app_becomes_active() -> Result<(), Box<dyn std::error::Error>> {
        for (schemas, key, plain, high) in
            [(Schemas::Cinnamon, CINNAMON_THEME, "Mint-Y", "HighContrast"), (Schemas::Gnome, GNOME_SWITCH, "false", "true")]
        {
            let schema = Schema::default();
            schema.says(key, plain);
            let (woken, wakes) = std::sync::mpsc::channel();
            let asks = schema.clone();
            let watcher = Watcher::spawn(
                true,
                move || {
                    let _ = woken.send(());
                },
                move |shared| async move {
                    let desktop = DesktopSettings::new(schemas, asks.ask());
                    desktop.begin(Some(Known { portal_contrast: Some(Contrast::Standard), ..Known::default() })).await;
                    desktop.publish(&shared);
                    desktop.follow(&shared).await;
                },
            )
            .ok_or("worker creation failed")?;
            let mut wakes = with_deadline(HANG_GUARD, "the first read", move || wakes.recv().map(|()| wakes))?;
            assert_eq!(watcher.contrast(), Some(Contrast::Standard), "{schemas:?}");
            for (text, expected) in [(high, Contrast::High), (plain, Contrast::Standard)] {
                watcher.set_active(false);
                schema.says(key, text);
                watcher.set_active(true);
                wakes = with_deadline(HANG_GUARD, "the read on activation", move || wakes.recv().map(|()| wakes))?;
                assert_eq!(watcher.contrast(), Some(expected), "{schemas:?} {text}");
            }
        }
        Ok(())
    }
    // The portal's 0 is no preference: the desktop's own answer still counts, but not one from before the portal's change.
    #[test]
    fn a_contrast_the_portal_changed_outdates_the_desktops_older_answer() {
        use futures_lite::future::block_on;
        let shared = Shared::new(false, Box::new(|| {}));
        let schema = Schema::default();
        schema.says(GNOME_SWITCH, "true");
        let desktop = DesktopSettings::new(Schemas::Gnome, schema.ask());
        block_on(desktop.begin(Some(Known { portal_contrast: Some(Contrast::Standard), ..Known::default() })));
        desktop.publish(&shared);
        assert_eq!(contrast(&shared), 2, "no preference leaves the answer to the desktop");

        let mut answers = Answers { desktop: Some(&desktop), ..Answers::default() };
        schema.says(GNOME_SWITCH, "false");
        answers.apply(&shared, STANDARD, CONTRAST_KEY, &Value::U32(0));
        assert_eq!(contrast(&shared), 2, "the change is not shown before the desktop has answered");
        follow_now(&desktop, &shared);
        assert_eq!(contrast(&shared), 1);

        answers.apply(&shared, STANDARD, CONTRAST_KEY, &Value::U32(1));
        assert_eq!(contrast(&shared), 2, "the portal asking for more wins at once");
        schema.asked();
        follow_now(&desktop, &shared);
        assert!(!schema.asked().contains(&GNOME_SWITCH), "and the desktop isn't asked");
        schema.says(GNOME_SWITCH, "true");
        answers.apply(&shared, STANDARD, CONTRAST_KEY, &Value::U32(0));
        assert_eq!(contrast(&shared), 2, "the contrast stands until the desktop has answered");
        follow_now(&desktop, &shared);
        assert_eq!(contrast(&shared), 2, "the desktop still asks for more");

        // A read that fails keeps the last answer, unless the portal's own is newer.
        schema.fails(GNOME_SWITCH);
        assert!(shared.schemas_due.0.try_send(()).is_ok());
        follow_now(&desktop, &shared);
        assert_eq!(contrast(&shared), 2, "a failed read on activation keeps the last answer");
        answers.apply(&shared, STANDARD, CONTRAST_KEY, &Value::U32(0));
        follow_now(&desktop, &shared);
        assert_eq!(contrast(&shared), 1, "the portal's newer answer counts where the desktop has none");
    }
    // A portal that starts again without the contrast key takes its earlier answer along: where the desktop has none
    // either, the contrast is unknown again.
    #[test]
    fn a_contrast_nothing_answers_any_more_is_unknown_again() {
        use futures_lite::future::block_on;
        for schemas in [Schemas::Gnome, Schemas::Cinnamon, Schemas::Other] {
            let shared = Shared::new(false, Box::new(|| {}));
            let desktop = DesktopSettings::new(schemas, Schema::default().ask());
            block_on(desktop.begin(Some(Known { portal_contrast: Some(Contrast::High), ..Known::default() })));
            desktop.publish(&shared);
            assert_eq!(contrast(&shared), 2, "{schemas:?}: the portal asks for more");
            block_on(desktop.begin(None));
            desktop.publish(&shared);
            assert_eq!(contrast(&shared), 2, "{schemas:?}: without a portal, what one said earlier stands");
            block_on(desktop.begin(Some(Known::default())));
            desktop.publish(&shared);
            assert_eq!(contrast(&shared), 0, "{schemas:?}: neither the portal nor the desktop has an answer");
        }
    }
    // A read that began before the portal's change may have seen the older setting, so its answer is dropped.
    #[test]
    fn a_read_from_before_the_portals_change_is_dropped() {
        use futures_lite::future::{block_on, poll_once};
        let shared = Shared::new(false, Box::new(|| {}));
        let (send, sent) = async_channel::unbounded::<&'static str>();
        let ask: Ask = Box::new(move |schema, key| {
            let sent = sent.clone();
            Box::pin(async move { if (schema, key) == GNOME_SWITCH { sent.recv().await.ok().map(str::to_owned) } else { None } })
        });
        let desktop = DesktopSettings::new(Schemas::Gnome, ask);
        desktop.started.set(true);
        assert!(shared.schemas_due.0.try_send(()).is_ok());
        let mut follow = std::pin::pin!(desktop.follow(&shared));
        assert_eq!(block_on(poll_once(follow.as_mut())), None);

        desktop.contrast_changed(&shared, Contrast::Standard);
        assert!(send.try_send("false").is_ok());
        assert_eq!(block_on(poll_once(follow.as_mut())), None);
        assert_eq!(contrast(&shared), 0, "the older read's answer is dropped");
        assert!(send.try_send("true").is_ok());
        assert_eq!(block_on(poll_once(follow.as_mut())), None);
        assert_eq!(contrast(&shared), 2, "and the schemas are read again");
    }
    // When a new portal session omits contrast, the published contrast stands until the new schema read is taken.
    #[test]
    fn the_published_contrast_stands_until_the_new_sessions_read_is_taken() {
        use futures_lite::future::{block_on, poll_once};
        let shared = Shared::new(false, Box::new(|| {}));
        let (send, sent) = async_channel::unbounded::<Option<&'static str>>();
        let ask: Ask = Box::new(move |schema, key| {
            let sent = sent.clone();
            Box::pin(async move { if (schema, key) == GNOME_SWITCH { sent.recv().await.ok().flatten().map(str::to_owned) } else { None } })
        });
        let desktop = DesktopSettings::new(Schemas::Gnome, ask);
        assert!(send.try_send(None).is_ok());
        block_on(desktop.begin(Some(Known { portal_contrast: Some(Contrast::Standard), ..Known::default() })));
        desktop.publish(&shared);
        assert_eq!(contrast(&shared), 1);

        assert!(shared.schemas_due.0.try_send(()).is_ok());
        let mut follow = std::pin::pin!(desktop.follow(&shared));
        assert_eq!(block_on(poll_once(follow.as_mut())), None);
        let mut begin = std::pin::pin!(desktop.begin(Some(Known::default())));
        assert_eq!(block_on(poll_once(begin.as_mut())), None);

        assert!(send.try_send(Some("false")).is_ok());
        assert_eq!(block_on(poll_once(follow.as_mut())), None);
        assert_eq!(contrast(&shared), 1, "the older read is dropped and the new one has not answered");

        assert!(send.try_send(Some("true")).is_ok());
        assert_eq!(block_on(poll_once(begin.as_mut())), Some(()));
        desktop.publish(&shared);
        assert_eq!(contrast(&shared), 2, "the new session's read counts");
    }
    // Only what the portal leaves to the schemas is asked for: once at the start, then on each message, never per retry.
    #[test]
    fn the_schemas_are_asked_once_and_for_what_the_portal_lacks() {
        use futures_lite::future::block_on;
        let shared = Shared::new(false, Box::new(|| {}));
        let schema = Schema::default();
        schema.says(GNOME_SWITCH, "true");
        schema.says(GNOME_MOTION, "false");
        schema.says(GNOME_TEXT, "1.25");
        let desktop = DesktopSettings::new(Schemas::Gnome, schema.ask());
        assert!(shared.schemas_due.0.try_send(()).is_ok());
        follow_now(&desktop, &shared);
        assert!(schema.asked().is_empty(), "the portal is asked first");
        let mut every_key = vec![GNOME_SWITCH, GNOME_MOTION, GNOME_TEXT];
        every_key.sort_unstable();
        for retry in [false, true, true] {
            block_on(desktop.begin(None));
            block_on(desktop.ended(&shared));
            assert_eq!(schema.asked(), if retry { vec![] } else { every_key.clone() });
        }
        desktop.publish(&shared);
        let published = |shared: &Shared| (contrast(shared), shared.motion.load(Ordering::Acquire), shared.text_scale.load(Ordering::Acquire));
        assert_eq!(published(&shared), (2, 2, 1.25_f32.to_bits()));

        schema.says(GNOME_MOTION, "true");
        schema.says(GNOME_TEXT, "1.5");
        assert!(shared.schemas_due.0.try_send(()).is_ok());
        follow_now(&desktop, &shared);
        assert_eq!(schema.asked(), every_key);
        assert_eq!(published(&shared), (2, 1, 1.5_f32.to_bits()), "motion and text size are read again too");

        // A portal without a contrast preference leaves the desktop's, and is not asked about twice when it starts again.
        let portal =
            Known { portal_contrast: Some(Contrast::Standard), gnome_motion: Some(false), portal_text_scale: Some(Some(1.0)), ..Known::default() };
        for asks in [vec![GNOME_SWITCH], vec![]] {
            block_on(desktop.begin(Some(portal)));
            desktop.publish(&shared);
            assert_eq!((schema.asked(), published(&shared)), (asks, (2, 1, 1.0_f32.to_bits())));
        }
        assert!(shared.schemas_due.0.try_send(()).is_ok());
        follow_now(&desktop, &shared);
        assert_eq!(schema.asked(), [GNOME_SWITCH], "the portal has the other two");

        // One that asked for more contrast left the desktop's unread, so the next session without a preference asks, and
        // so does one whose portal lacks what the last one had. No older answer of the schemas comes back meanwhile.
        block_on(desktop.begin(Some(Known { portal_contrast: Some(Contrast::High), ..portal })));
        block_on(desktop.ended(&shared));
        assert!(schema.asked().is_empty());
        block_on(desktop.begin(Some(portal)));
        assert_eq!(schema.asked(), [GNOME_SWITCH]);
        schema.fails(GNOME_TEXT);
        schema.says(GNOME_SWITCH, "false");
        block_on(desktop.begin(Some(Known { portal_contrast: Some(Contrast::High), ..portal })));
        block_on(desktop.ended(&shared));
        block_on(desktop.begin(Some(Known::default())));
        desktop.publish(&shared);
        assert_eq!(schema.asked(), every_key);
        assert_eq!(published(&shared), (1, 1, 1.0_f32.to_bits()), "the text size of before the portal had one is gone");

        // Neither a failed reconnect nor an activation before the next session replaces what the portal last asked for.
        block_on(desktop.begin(Some(Known { motion: Some(true), ..Known::default() })));
        desktop.publish(&shared);
        schema.asked();
        block_on(desktop.ended(&shared));
        block_on(desktop.begin(None));
        assert!(shared.schemas_due.0.try_send(()).is_ok());
        follow_now(&desktop, &shared);
        assert_eq!((schema.asked(), published(&shared).1), (every_key, 2));

        let other = DesktopSettings::new(Schemas::Other, schema.ask());
        block_on(other.begin(None));
        assert!(schema.asked().is_empty(), "another desktop's schemas are never asked");
    }
    // A hang guard only: each wait under it ends at a message the worker sends, so a run that works
    // never reaches the limit.
    const HANG_GUARD: Duration = Duration::from_secs(60);
    use zbus::zvariant::Value;
    fn caret(shared: &Shared) -> Option<CaretBlink> {
        CaretBlink::from_code(shared.caret.load(Ordering::Acquire))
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
    /// A settings portal at the other end of a socket, and what the watcher under test published from it.
    struct Portal {
        connection: zbus::Connection,
        has: Vec<(&'static str, &'static str, Value<'static>)>,
        /// Whether calls for the caret's keys wait in `held` instead of being answered.
        holds_caret: Cell<bool>,
        held: std::cell::RefCell<Vec<zbus::Message>>,
        shared: Shared,
        wakes: async_channel::Receiver<()>,
        /// The desktop's own schemas, which answer nothing until a test says so.
        schema: Schema,
        desktop: DesktopSettings,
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
                if self.holds_caret.get() && [CARET_KEY, CARET_TIME_KEY].contains(&key.as_str()) {
                    self.held.borrow_mut().push(call);
                } else {
                    self.answer(&call).await?;
                }
            }
            Ok(())
        }
        /// Answers the caret calls held so far, and each later one as it comes.
        async fn release_caret(&self) -> zbus::Result<()> {
            self.holds_caret.set(false);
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
    /// Runs `with_portal_on` on a GNOME desktop, or on one with no schemas of its own.
    fn with_portal<T: Send + 'static>(
        gnome: bool,
        has: Vec<(&'static str, &'static str, Value<'static>)>,
        holds_caret: bool,
        user: impl AsyncFnOnce(&Portal) -> zbus::Result<T> + Send + 'static,
    ) -> zbus::Result<(T, bool)> {
        with_portal_on(if gnome { Schemas::Gnome } else { Schemas::Other }, has, holds_caret, user)
    }
    /// Runs one watcher session against a portal that has the settings `has`, on the desktop of `schemas`, until `user` is
    /// done. Gives its output and whether the session counted as connected, or an error when the session ends first.
    fn with_portal_on<T: Send + 'static>(
        schemas: Schemas,
        has: Vec<(&'static str, &'static str, Value<'static>)>,
        holds_caret: bool,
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
            let schema = Schema::default();
            let desktop = DesktopSettings::new(shared.schemas, schema.ask());
            let portal =
                Portal { connection: portal?, has, holds_caret: Cell::new(holds_caret), held: Default::default(), shared, wakes, schema, desktop };
            // The fallbacks count as used, so the test never runs this system's `gsettings`.
            let mut fallbacks = super::Fallbacks {
                theme_used: true,
                layout_used: true,
                icons_used: true,
                motion_used: true,
                path: None,
                config_home: None,
                sandboxed: false,
            };
            let gnome_caret = GnomeCaret::default();
            let mut connected = false;
            let session = async {
                super::watch_connection(&portal.shared, &gnome_caret, &portal.desktop, &mut fallbacks, &mut connected, app).await;
                Err(zbus::Error::Failure("the session ended".to_owned()))
            };
            let session = or(session, async {
                portal.desktop.follow(&portal.shared).await;
                Err(zbus::Error::Failure("the schemas are no longer followed".to_owned()))
            });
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
            portal.until(|shared| caret(shared).is_some()).await;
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
            portal.release_caret().await?;
            portal.until(|shared| caret(shared) == CaretBlink::from_millis(923, 923)).await;
            Ok(at_theme)
        })?;
        assert_eq!(early, None, "the theme comes while the caret's calls are unanswered");
        Ok(())
    }
    // While a portal session runs, the desktop's own contrast follows an activation and the portal's change signal.
    #[test]
    fn a_portal_without_a_contrast_preference_leaves_it_to_the_desktop_while_it_runs() -> Result<(), Box<dyn std::error::Error>> {
        let has = vec![(STANDARD, super::KEY, Value::U32(1)), (STANDARD, CONTRAST_KEY, Value::U32(0))];
        with_portal(true, has, false, async |portal| {
            portal.until(|shared| contrast(shared) == 1).await;
            portal.schema.says(GNOME_SWITCH, "true");
            let _ = portal.shared.schemas_due.0.try_send(());
            portal.until(|shared| contrast(shared) == 2).await;
            portal.schema.says(GNOME_SWITCH, "false");
            let change = (STANDARD, CONTRAST_KEY, Value::U32(0));
            portal.connection.emit_signal(None::<&str>, super::PATH, super::IFACE, "SettingChanged", &change).await?;
            portal.until(|shared| contrast(shared) == 1).await;
            Ok(())
        })?;
        Ok(())
    }
    // What the portal alone decides is published at once, while a read of the desktop's own schemas never ends. The theme
    // comes after that read, so its absence shows that the read still runs.
    #[test]
    fn the_portals_final_answers_do_not_wait_for_the_desktops_own() -> Result<(), Box<dyn std::error::Error>> {
        let has = vec![
            (STANDARD, super::KEY, Value::U32(1)),
            (STANDARD, CONTRAST_KEY, Value::U32(1)),
            (STANDARD, MOTION_KEY, Value::U32(1)),
            (GNOME, super::TEXT_SCALE_KEY, Value::F64(1.25)),
        ];
        let (published, _) = with_portal(true, has, false, async |portal| {
            let _ = portal.schema.hangs(GNOME_MOTION).recv().await;
            let shared = &portal.shared;
            Ok((contrast(shared), shared.motion.load(Ordering::Acquire), shared.text_scale.load(Ordering::Acquire), shared.get()))
        })?;
        assert_eq!(published, (2, 2, 1.25_f32.to_bits(), None), "contrast, reduced motion and the text size, before the theme");
        Ok(())
    }
    // A portal that starts again takes its earlier contrast back only by saying that it has no such key, not by an answer
    // that can't be read.
    #[test]
    fn a_failed_contrast_read_keeps_what_the_portal_said_earlier() -> Result<(), Box<dyn std::error::Error>> {
        let theme = (STANDARD, super::KEY, Value::U32(1));
        let malformed = (STANDARD, CONTRAST_KEY, Value::from("high"));
        for (has, expected) in [(vec![theme.clone(), malformed], 2), (vec![theme], 0)] {
            let (published, _) = with_portal(true, has, false, async |portal| {
                let earlier = Known { portal_contrast: Some(Contrast::High), ..Known::default() };
                portal.desktop.begin(Some(earlier)).await;
                portal.desktop.publish(&portal.shared);
                portal.until(|shared| shared.get() == Some(Theme::Dark)).await;
                Ok(contrast(&portal.shared))
            })?;
            assert_eq!(published, expected);
        }
        Ok(())
    }
    // A missing contrast key takes the earlier contrast back also when the portal answers for nothing else, and leaves the
    // earlier motion. Without that, the session ends with an error once the held caret calls are given up.
    #[test]
    fn a_portal_that_only_lacks_the_contrast_key_takes_the_earlier_contrast_back() -> Result<(), Box<dyn std::error::Error>> {
        let ((earlier, motion), _) = with_portal(true, Vec::new(), true, async |portal| {
            portal.schema.says(GNOME_MOTION, "true");
            let known = Known { portal_contrast: Some(Contrast::High), motion: Some(true), ..Known::default() };
            portal.desktop.begin(Some(known)).await;
            portal.desktop.publish(&portal.shared);
            let earlier = contrast(&portal.shared);
            portal.until(|shared| contrast(shared) == 0).await;
            Ok((earlier, portal.shared.motion.load(Ordering::Acquire)))
        })?;
        assert_eq!(earlier, 2, "the earlier portal asked for more contrast");
        assert_eq!(motion, 2, "the earlier portal still asks for reduced motion");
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
        let desktop = DesktopSettings::new(Schemas::Other, Schema::default().ask());
        let mut answers = Answers { desktop: Some(&desktop), ..Answers::default() };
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
