//! Roving focus groups and type-ahead matching.

use crate::intent::{Granularity, MoveMods, NavMove};

use super::step::{NavShape, NavState};

/// Whether a roving group matches typed letters to entries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Letters {
    /// Letters do nothing.
    #[default]
    None,
    /// Letters build a prefix that picks the next matching entry.
    TypeAhead,
}

/// A roving group's rules: one Tab stop whose members take moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Roving {
    /// The navigation shape.
    pub shape: NavShape,
    /// Whether a move past an end continues at the other end.
    pub wrap: bool,
    /// Whether Home and End move to the ends.
    pub home_end: bool,
    /// Rows a Page key covers, `None` when Page keys are not the group's.
    pub page: Option<usize>,
    /// Whether letters pick entries.
    pub letters: Letters,
    /// The arrows the group takes; the others reach the focused member.
    pub arrows: Arrows,
    /// `WrappedGrid`: the column of the first member when blank cells come before it, `None` when members fill the
    /// rows from the first column.
    pub first_column: Option<usize>,
    /// Whether a move the group cannot make (a step past its first or last row, say) reaches the owning component
    /// instead of being dropped.
    pub hands_back: bool,
    /// Whether the focused member is no lead, so the next move is a first move: forward moves land on the first
    /// enabled member, backward moves on the last.
    pub no_lead: bool,
    /// Whether Left and Right with the lead modifier (Ctrl, Cmd on macOS; `lead_step`) reach the focused member instead
    /// of moving the focus: a table header moves its column with them.
    pub keeps_lead_moves: bool,
    /// Whether a move with `MoveMods.extend` reaches the focused member instead of moving the focus.
    pub keeps_extend_moves: bool,
    /// In a shape with columns (`WrappedGrid`, `BoundedGrid`) each row is its own Tab entry at its first stop; Tab and
    /// Shift+Tab leave the row, arrows still cross rows. Other shapes ignore it.
    pub row_stops: bool,
    /// A member stop that keeps `BlockArrows` keeps `VerticalArrows` instead, so the group takes Left and Right from
    /// it; other members keep their keys.
    pub vertical_members: bool,
    /// The grid this group is one row of, by name: every group that names it is a row, in document order, and rows may
    /// differ in length. Each row is a Tab entry of its own, entered at the member it last held the focus at; Up and
    /// Down go to the same place in the row beside it.
    pub grid: Option<&'static str>,
}

/// Which arrow keys a roving group moves its lead with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Arrows {
    /// Every arrow.
    #[default]
    All,
    /// Left and Right only: Up and Down reach the focused member, as a menu bar title opens its menu with Down.
    Horizontal,
    /// Up and Down only: Left and Right reach the focused member, as a menu moves to its neighbour with them.
    Vertical,
    /// None: every arrow reaches the focused member, as each marker of a colour disc moves with them.
    None,
}

impl Roving {
    /// A group of `shape` with Home and End, no wrap, no paging and no letters.
    pub const fn new(shape: NavShape) -> Roving {
        Roving {
            shape,
            wrap: false,
            home_end: true,
            page: None,
            letters: Letters::None,
            arrows: Arrows::All,
            first_column: None,
            hands_back: false,
            no_lead: false,
            keeps_lead_moves: false,
            keeps_extend_moves: false,
            row_stops: false,
            vertical_members: false,
            grid: None,
        }
    }

    /// Whether each row of a grid shape is its own Tab entry.
    pub const fn row_stops(mut self, on: bool) -> Self {
        self.row_stops = on;
        self
    }

    /// Whether member stops that keep `BlockArrows` keep `VerticalArrows` instead.
    pub const fn vertical_members(mut self, on: bool) -> Self {
        self.vertical_members = on;
        self
    }

    /// The group is one row of the grid `name` (`grid`): the group takes Left and Right, and the grid Up and Down. Rows
    /// of two grids may stand between each other, as the controls and the steps of each channel of a step sequencer do.
    pub const fn grid_row(mut self, name: &'static str) -> Self {
        self.grid = Some(name);
        self.arrows = Arrows::Horizontal;
        self
    }

    /// Whether moves wrap.
    pub const fn wrap(mut self, on: bool) -> Self {
        self.wrap = on;
        self
    }

    /// Whether Home and End move to the ends.
    pub const fn home_end(mut self, on: bool) -> Self {
        self.home_end = on;
        self
    }

    /// Rows a Page key covers.
    pub const fn page(mut self, rows: Option<usize>) -> Self {
        self.page = rows;
        self
    }

    /// Whether letters pick entries.
    pub const fn letters(mut self, letters: Letters) -> Self {
        self.letters = letters;
        self
    }

    /// The arrows the group takes.
    pub const fn arrows(mut self, arrows: Arrows) -> Self {
        self.arrows = arrows;
        self
    }

    /// The column of the first member of a wrapped grid with `column` blank cells before it: Up and Down keep the
    /// column, Home and End go to the ends of the row.
    pub const fn first_column(mut self, column: usize) -> Self {
        self.first_column = Some(column);
        self
    }

    /// A move the group cannot make reaches the owning component, which may page or change what the group shows.
    pub const fn hands_back(mut self) -> Self {
        self.hands_back = true;
        self
    }

    /// Left and Right with the lead modifier reach the focused member.
    pub const fn keeps_lead_moves(mut self) -> Self {
        self.keeps_lead_moves = true;
        self
    }

    /// A move with `MoveMods.extend` reaches the focused member (the twin of `keeps_lead_moves`).
    pub const fn keeps_extend_moves(mut self) -> Self {
        self.keeps_extend_moves = true;
        self
    }

    /// Whether the focused member is no lead: the next move starts at an end, as from a group with no lead.
    pub const fn no_lead(mut self, on: bool) -> Self {
        self.no_lead = on;
        self
    }

    /// The row of the member at `member` when each row is its own Tab entry (`row_stops` on a shape with columns), as
    /// the grid step lays members out: after the blank cells of `first_column` in the first row. `None` for every other
    /// group, which is one Tab entry.
    pub const fn row_of(&self, member: usize) -> Option<usize> {
        if !self.row_stops {
            return None;
        }
        let columns = match self.shape {
            NavShape::WrappedGrid { columns, .. } => columns,
            NavShape::BoundedGrid { columns, .. } => columns,
            _ => return None,
        };
        if columns == 0 {
            return None;
        }
        let blanks = match self.first_column {
            Some(column) => column % columns,
            None => 0,
        };
        Some((member + blanks) / columns)
    }

    /// The state a step over this group starts from, at `lead`, or from no lead when the group has none.
    pub const fn state(&self, lead: Option<usize>) -> NavState {
        let lead = if self.no_lead { None } else { lead };
        let page = match self.page {
            Some(rows) if rows > 0 => rows,
            _ => 10,
        };
        NavState { lead, anchor: None, page, wrap: self.wrap, column: 0 }
    }

    /// Whether the group handles `mv` with `mods`: Page moves only with a page size and without `lead` (on a document
    /// canvas that scrolls sideways), Start and End only with Home and End, and no `lead_step` in a group that
    /// `keeps_lead_moves`.
    pub const fn takes(&self, mv: NavMove, mods: MoveMods) -> bool {
        match mv {
            _ if self.keeps_extend_moves && mods.extend => false,
            _ if self.keeps_lead_moves && lead_step(mv, mods).is_some() => false,
            NavMove::PageUp | NavMove::PageDown => self.page.is_some() && !mods.lead,
            NavMove::Start | NavMove::End => self.home_end,
            NavMove::Back | NavMove::Forward => matches!(self.arrows, Arrows::All | Arrows::Horizontal),
            NavMove::Up | NavMove::Down => matches!(self.arrows, Arrows::All | Arrows::Vertical),
        }
    }
}

/// The step Left or Right with the lead modifier makes, physical as the arrows are: Ctrl+Left and Ctrl+Right (Back
/// and Forward with the lead), and Cmd+Left and Cmd+Right on macOS, which the key table makes a move to the start or
/// end of the line.
pub const fn lead_step(mv: NavMove, mods: MoveMods) -> Option<NavMove> {
    if !mods.lead {
        return None;
    }
    match mv {
        NavMove::Back | NavMove::Forward => Some(mv),
        NavMove::Start if matches!(mods.by, Granularity::Line) => Some(NavMove::Back),
        NavMove::End if matches!(mods.by, Granularity::Line) => Some(NavMove::Forward),
        _ => None,
    }
}

/// Typed letters of the last second as one prefix.
#[derive(Clone, Debug, Default)]
pub struct TypeAhead {
    buffer: String,
    last: f64,
}

impl TypeAhead {
    /// The seconds after which the next letter starts a new prefix.
    const RESET_AFTER: f64 = 1.0;

    /// An empty buffer.
    pub const fn new() -> Self {
        TypeAhead { buffer: String::new(), last: f64::NEG_INFINITY }
    }

    /// Adds `letter` typed at `now` seconds and returns the prefix, its letters as typed: case is the caller's fold,
    /// applied in `pick`, so it follows the interface language.
    pub fn push(&mut self, letter: char, now: f64) -> &str {
        if now - self.last > Self::RESET_AFTER {
            self.buffer.clear();
        }
        self.last = now;
        self.buffer.push(letter);
        &self.buffer
    }

    /// The entry a prefix picks: the first match from the position after `from` when the prefix is one letter or one
    /// repeated letter (so repeating a letter cycles), from `from` itself for a longer prefix, wrapping at the end.
    /// `fold` folds the prefix once and each label before they are compared, so the repeated-letter test reads the
    /// folded prefix too.
    pub fn pick<'a>(
        prefix: &str,
        from: Option<usize>,
        len: usize,
        label: impl Fn(usize) -> std::borrow::Cow<'a, str>,
        fold: impl Fn(&str) -> String,
    ) -> Option<usize> {
        if len == 0 || prefix.is_empty() {
            return None;
        }
        let folded = fold(prefix);
        // A prefix that folds to nothing would match every label, the empty ones of headings included.
        let first = folded.chars().next()?;
        let count = folded.chars().count();
        let repeated = count > 1 && folded.chars().all(|c| c == first);
        let needle: String = if repeated { first.to_string() } else { folded };
        let start = match from {
            Some(at) if repeated || count == 1 => at.saturating_add(1),
            Some(at) => at,
            None => 0,
        } % len;
        (0..len).map(|offset| (start + offset) % len).find(|&at| fold(&label(at)).starts_with(&needle))
    }
}
