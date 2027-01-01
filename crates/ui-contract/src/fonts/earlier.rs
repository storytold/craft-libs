//! Text laid out with the faces a context had earlier: a row on screen keeps its look when a face comes.
//!
//! egui draws a family with all the faces it has, and makes its atlas anew when one comes, so an old layout cannot be painted
//! again. A look is a family of its own instead: the faces of the family it stands for, without those that came later. egui
//! asks for its faces when text is first laid out in it, and the one in which nothing is laid out costs nothing.

use super::StackFacts;
use super::stack;
use crate::runtime::egui::fonts as egui_fonts;
use crate::runtime::egui::{memory, pass};
use craft_behavior::FacesNow;
use egui::epaint::text::{FallbackRequest, FontInsert, FontProvider};
use egui::{Context, FontFamily, ViewportId};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

/// The faces a context had: which of [`FacesNow`] decide what draws a character.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Earlier {
    /// The shelf of the faces loaded on demand, and how many of them there were.
    pub(crate) shelf: u64,
    pub(crate) loaded: u32,
    /// Stands for what the providers found.
    open: u64,
}

/// What the name of a look's family starts with.
const MARK: &str = "craft-ui earlier";

impl Earlier {
    pub(crate) const fn new(faces: &FacesNow) -> Self {
        Earlier { shelf: faces.shelf, loaded: faces.loaded, open: faces.open }
    }

    /// The faces it is of.
    pub(crate) const fn faces(self) -> FacesNow {
        FacesNow::new(self.shelf, self.loaded, self.open)
    }

    /// The family that draws as `family` did.
    pub(crate) fn family(self, family: &FontFamily) -> FontFamily {
        let (kind, name) = match family {
            FontFamily::Proportional => ("proportional", ""),
            FontFamily::Monospace => ("monospace", ""),
            FontFamily::Name(name) => ("name", &**name),
        };
        FontFamily::Name(format!("{MARK}/{:x}/{}/{:x}/{kind}/{name}", self.shelf, self.loaded, self.open).into())
    }

    /// The look and the family it stands for; `None` for a family that is no look.
    pub(crate) fn parse(family: &FontFamily) -> Option<(Earlier, FontFamily)> {
        let FontFamily::Name(name) = family else { return None };
        let mut parts = name.strip_prefix(MARK)?.strip_prefix('/')?.splitn(5, '/');
        let shelf = u64::from_str_radix(parts.next()?, 16).ok()?;
        let loaded = parts.next()?.parse().ok()?;
        let open = u64::from_str_radix(parts.next()?, 16).ok()?;
        let family = match (parts.next()?, parts.next()?) {
            ("proportional", _) => FontFamily::Proportional,
            ("monospace", _) => FontFamily::Monospace,
            (_, name) => FontFamily::Name(name.into()),
        };
        Some((Earlier { shelf, loaded, open }, family))
    }
}

/// The family `family` stands for: itself but for a look.
pub(super) fn plain(family: &FontFamily) -> FontFamily {
    Earlier::parse(family).map_or_else(|| family.clone(), |(_, family)| family)
}

/// Text is laid out with other faces than those at hand until this is dropped.
pub(crate) struct Look {
    ctx: Context,
    before: Option<Earlier>,
}

impl Look {
    /// Text of `ctx` is laid out as with the faces of `look` from now on, or with those at hand for `None`.
    pub(crate) fn enter(ctx: &Context, look: Option<Earlier>) -> Self {
        // Before the first definitions no text is laid out with a family that is served.
        let look = look.filter(|look| egui_fonts::serve_earlier(ctx, *look, &stack::interface_families(ctx)));
        if let Some(look) = look {
            hold_open(ctx, look.open);
        }
        Look { ctx: ctx.clone(), before: stack::set_earlier(ctx, look) }
    }

    /// The look that text of `ctx` is laid out in now, if it is not the one of the faces at hand.
    pub(crate) fn current(ctx: &Context) -> Option<Earlier> {
        stack::stack_facts(ctx).earlier
    }
}

impl Drop for Look {
    fn drop(&mut self) {
        stack::set_earlier(&self.ctx, self.before);
    }
}

/// The family to lay text of `family` out in, a family of a document or of the app's own.
pub(crate) fn family_in(ctx: &Context, facts: StackFacts, family: FontFamily) -> FontFamily {
    match facts.earlier {
        Some(look) if egui_fonts::serve_earlier(ctx, look, std::slice::from_ref(&family)) => look.family(&family),
        _ => family,
    }
}

/// What the providers of a context said of themselves when it had what an `open` stands for.
type Numbers = Arc<(u64, Vec<u64>)>;

static TOLD: Mutex<Vec<Numbers>> = Mutex::new(Vec::new());
/// The most of them kept that no text on screen needs: a context has another one when its providers change, or have read more
/// fonts.
const MOST_TOLD: usize = 64;

/// What the text of a context was laid out with in the last frame of each of its windows and in the one that runs: these are
/// never forgotten, as an old look needs them for each character that it has not drawn yet.
#[derive(Default)]
struct InUse(HashMap<ViewportId, Uses>);

#[derive(Default)]
struct Uses {
    frame: u64,
    before: Vec<Numbers>,
    now: Vec<Numbers>,
}

/// Remembers that `open` stands for providers of `ctx` which said `numbers` of themselves, and that text is laid out with them.
pub(super) fn tell(ctx: &Context, open: u64, numbers: &[u64]) {
    let mut told = TOLD.lock().unwrap_or_else(PoisonError::into_inner);
    let known = told.iter().find(|known| known.0 == open).cloned();
    let known = known.unwrap_or_else(|| {
        let most = told.len().saturating_sub(MOST_TOLD - 1);
        let mut gone = 0;
        // One that a context uses is held by that too.
        told.retain(|known| {
            let goes = gone < most && Arc::strong_count(known) == 1;
            gone += usize::from(goes);
            !goes
        });
        let new = Arc::new((open, numbers.to_vec()));
        told.push(Arc::clone(&new));
        new
    });
    drop(told);
    hold(ctx, known);
}

/// Text of `ctx` is laid out with what `open` stands for in the running frame.
fn hold_open(ctx: &Context, open: u64) {
    let known = TOLD.lock().unwrap_or_else(PoisonError::into_inner).iter().find(|known| known.0 == open).cloned();
    if let Some(known) = known {
        hold(ctx, known);
    }
}

fn hold(ctx: &Context, known: Numbers) {
    let window = ctx.viewport_id();
    let frame = pass::frame_nr(ctx, window);
    let is_new = memory::with::<InUse, _>(ctx, |windows| !windows.0.contains_key(&window));
    let live = if is_new { pass::live_viewports(ctx) } else { Vec::new() };
    memory::with::<InUse, _>(ctx, |windows| {
        if is_new {
            windows.0.retain(|of, _| live.contains(of));
        }
        let uses = windows.0.entry(window).or_default();
        if uses.frame != frame {
            uses.frame = frame;
            uses.before = std::mem::take(&mut uses.now);
        }
        if !uses.now.iter().any(|one| one.0 == known.0) {
            uses.now.push(known);
        }
    });
}

/// Wraps a provider that finds other fonts when it has read more of them, so that it finds none for a look from before.
pub(super) struct AsEarlier(pub(super) Arc<dyn FontProvider>);

impl FontProvider for AsEarlier {
    fn fonts_for_family(&self, family: &FontFamily) -> Vec<FontInsert> {
        self.0.fonts_for_family(family)
    }

    fn font_for(&self, request: &FallbackRequest<'_>) -> Option<FontInsert> {
        let Some((look, family)) = Earlier::parse(request.family) else { return self.0.font_for(request) };
        let is_as_it_was = || {
            let told = TOLD.lock().unwrap_or_else(PoisonError::into_inner);
            let then = told.iter().find(|known| known.0 == look.open).cloned();
            drop(told);
            // One without a fingerprint is the same as long as it is there.
            then.zip(self.0.fingerprint()).is_none_or(|(then, now)| then.1.contains(&now))
        };
        is_as_it_was().then(|| self.0.font_for(&FallbackRequest { cluster: request.cluster, family: &family })).flatten()
    }

    fn fingerprint(&self) -> Option<u64> {
        self.0.fingerprint()
    }
}

#[cfg(all(feature = "testing", any(test, feature = "suite")))]
pub(crate) mod trials {
    use super::{AsEarlier, Earlier, MOST_TOLD, TOLD, hold_open, tell};
    use crate::testing::trial;
    use craft_behavior::FacesNow;
    use egui::epaint::text::{FallbackRequest, FontInsert, FontProvider};
    use egui::{Context, FontData, FontFamily, RawInput};
    use std::sync::{Arc, PoisonError};

    /// Finds a font for everything, and says so with a number that an earlier look does not know.
    struct Since;

    impl FontProvider for Since {
        fn fonts_for_family(&self, _: &FontFamily) -> Vec<FontInsert> {
            Vec::new()
        }

        fn font_for(&self, _: &FallbackRequest<'_>) -> Option<FontInsert> {
            Some(FontInsert::new("since", FontData::from_static(&[]), Vec::new()))
        }

        fn fingerprint(&self) -> Option<u64> {
            Some(2)
        }
    }

    /// A row that keeps its look finds no font that came later for a character it has not drawn yet, however many other sets of
    /// fonts there were since, in this window or others, and those that nobody uses are forgotten.
    #[trial]
    fn a_look_on_screen_is_never_forgotten() {
        const OPEN: u64 = 0xEA_0001;
        let (ctx, other) = (Context::default(), Context::default());
        let look = Earlier::new(&FacesNow::new(0, 0, OPEN));
        let family = look.family(&FontFamily::Proportional);
        let finds = || AsEarlier(Arc::new(Since)).font_for(&FallbackRequest { cluster: "ع", family: &family }).is_some();
        let knows = || TOLD.lock().unwrap_or_else(PoisonError::into_inner).iter().any(|known| known.0 == OPEN);
        let more = |from: u64| {
            for at in 0..2 * MOST_TOLD as u64 {
                other.run_ui(RawInput::default(), |_| tell(&other, OPEN + from + at, &[1])).textures_delta.clear();
            }
        };
        ctx.run_ui(RawInput::default(), |_| tell(&ctx, OPEN, &[1])).textures_delta.clear();
        for turn in 0..3 {
            more(1_000 * (turn + 1));
            assert!(knows() && !finds(), "turn {turn}");
            ctx.run_ui(RawInput::default(), |_| hold_open(&ctx, OPEN)).textures_delta.clear();
        }
        for at in 0..2 {
            ctx.run_ui(RawInput::default(), |_| tell(&ctx, OPEN + 500 + at, &[1])).textures_delta.clear();
        }
        more(9_000);
        assert!(!knows(), "nothing uses it any more");
    }

    #[trial]
    fn a_look_names_the_family_it_stands_for() {
        let look = Earlier::new(&FacesNow::new(u64::MAX, 3, 77));
        for family in [FontFamily::Proportional, FontFamily::Monospace, FontFamily::Name("a/b doc".into()), FontFamily::Name("".into())] {
            assert_eq!(Earlier::parse(&look.family(&family)), Some((look, family.clone())));
            assert_eq!(Earlier::parse(&family), None);
        }
    }
}
