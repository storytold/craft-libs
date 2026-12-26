//! When to look for the X11 window of a window the app opened.

/// The search for a window's X11 window, which the window manager lists some time after it opened.
#[derive(Clone, Debug, Default)]
pub struct X11Search {
    /// How often the window was looked for in vain.
    misses: i32,
    /// The pass time of the next search.
    due: f64,
    /// The title and place it was last looked for at.
    sought: Option<(String, [i32; 2])>,
}

impl X11Search {
    /// The searches before the window counts as one the window manager does not list, until its title or place changes.
    const SEARCHES: i32 = 7;
    /// The seconds after the first search, which double with each.
    const SECONDS: f64 = 0.05;

    /// Whether to look for the window with `title` at `origin` at the pass time `now`. A window that moves or changes its
    /// title is looked for again, no sooner than the last search set.
    pub fn is_due(&mut self, title: &str, origin: [i32; 2], now: f64) -> bool {
        if now < self.due {
            return false;
        }
        if self.misses >= Self::SEARCHES && self.sought.as_ref().is_none_or(|(sought, at)| sought != title || *at != origin) {
            self.misses = 0;
        }
        self.misses < Self::SEARCHES
    }

    /// Notes that no window with `title` was found at `origin`; returns the seconds until the next search.
    pub fn missed(&mut self, title: String, origin: [i32; 2], now: f64) -> f64 {
        let wait = Self::SECONDS * 2f64.powi(self.misses);
        *self = X11Search { misses: self.misses + 1, due: now + wait, sought: Some((title, origin)) };
        wait
    }
}

#[cfg(test)]
mod tests {
    use super::X11Search;

    /// Looks for the window until no search is due any more; returns the time after that.
    fn exhaust(search: &mut X11Search, title: &str, origin: [i32; 2], from: f64) -> f64 {
        let end = from + 100.0;
        let mut now = from;
        #[expect(clippy::while_float, reason = "100 turns of 1 second")]
        while now < end {
            if search.is_due(title, origin, now) {
                search.missed(title.to_owned(), origin, now);
            }
            now += 1.0;
        }
        assert!(!search.is_due(title, origin, now), "the same window is not looked for forever");
        now
    }

    /// A window that was not found stays unsearched until it moves or changes its title, and then not before the wait ends.
    #[test]
    fn a_window_that_was_not_found_is_looked_for_again_once_it_moves_or_changes_its_title() {
        let mut search = X11Search::default();
        let now = exhaust(&mut search, "a", [0, 0], 0.0);
        assert!(search.is_due("a", [5, 0], now), "it moved");
        search.missed("a".to_owned(), [5, 0], now);
        assert!(!search.is_due("a", [6, 0], now), "a window that keeps moving is not looked for in every pass");
        let now = exhaust(&mut search, "a", [6, 0], now);
        assert!(search.is_due("b", [6, 0], now), "its title changed");
    }
}
