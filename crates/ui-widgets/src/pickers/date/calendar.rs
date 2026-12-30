//! `Calendar`: one page of a date picker's popover: the title with the previous and next buttons, and the days,
//! months or years of the page as cells.
//!
//! The page the calendar shows is its [`CalendarView`], which the host keeps and the calendar's output moves. The
//! cells are the members of one roving group over a wrapped grid whose first column is the month's first weekday, so
//! the arrows keep a week a row. A move the grid cannot make (past the first or last row) reaches `update`, which
//! changes the page and asks for focus on the cell the move lands on.

use super::{DatePrecision, LAST_YEAR, PickedDate};
use crate::buttons::IconButton;
use crate::contract::{
    Access, Common, Component, Cx, Focus as _, MeasureCx, Name, Outcome, PaintUi, PartsCx, Pointer as _, Props as _, Role, Styled as _,
    WordSetCx as _,
};
use crate::pickers::words::PickerWords;
use crate::primitives::{HAlign, PaintShape, StrokeWidth, TextRun};
use crate::runtime::access::GridPlace;
use crate::runtime::env::EnvView;
use crate::runtime::focus::{KeepKeys, KeyUse};
use crate::style::{ComponentStyle, Flags, FocusLook, Ink, State, StateMix, StateSet, StyleColor, StyleCx, TextLook, TypeRole, UiTokens};
use craft_behavior::{Flow, IconId, Metrics, NavMove, NavShape, PartKey, PartRef, Roving, Sense};
use craft_i18n::{CalendarDate, DateFormat, DateLength, DateStyle, DateTime, Format, LocalDate, NameLength, Weekday};
use craft_keymap::{Chord, Key, Mods};
use craft_theme::{Rgba, Stateful, States};
use egui::{CornerRadius, Rect, Response, Vec2, vec2};
use std::sync::Arc;

/// Years on a Year page.
const YEARS_PER_PAGE: i32 = 12;
/// Columns of a Day page, a Month page and a Year page.
const DAY_COLUMNS: usize = 7;
const PICK_COLUMNS: usize = 4;
/// The cells a step Up or Down moves over, as page keys.
const DAY_STRIDE: i32 = DAY_COLUMNS as i32;
const PICK_STRIDE: i32 = PICK_COLUMNS as i32;
/// Rows a page is sized for: the most weeks a month spans.
const ROWS: usize = 6;
/// The chord that goes up a level on a navigation page, the keyboard path of the title.
const UP_A_LEVEL: Chord = Chord::new(Mods::CTRL, Key::Up);

/// A cell of the page, indexed by its day, month number or year.
const DAY: PartKey = PartKey::new("day");
const PREVIOUS: PartKey = PartKey::new("previous");
const NEXT: PartKey = PartKey::new("next");
const TITLE: PartKey = PartKey::new("title");

const PREVIOUS_ICON: &str = "chevron_left";
const NEXT_ICON: &str = "chevron_right";

/// The month's days laid out in weeks starting on `first_weekday`: `None` before the 1st and after the last day, so
/// the length is a multiple of 7; empty for a month outside 1 to 12. The months are Gregorian; [`local_month_grid`]
/// lays out a month of the region's calendar.
pub fn month_grid(year: i32, month: u8, first_weekday: Weekday) -> Vec<Option<u8>> {
    let Some(first) = CalendarDate::new(i64::from(year), month, 1) else {
        return Vec::new();
    };
    weeks(first.weekday(), CalendarDate::days_in_month(i64::from(year), month), first_weekday)
}

/// [`month_grid`] for a month of the calendar `dates` writes (Persian months start on other days and differ in
/// length); empty for a month that does not exist.
pub fn local_month_grid(dates: &DateFormat, year: i32, month: u8) -> Vec<Option<u8>> {
    let days = dates.local_days_in_month(year, month);
    match dates.from_local(LocalDate { year, month, day: 1 }) {
        Some(first) if days > 0 => weeks(first.weekday(), days, dates.first_weekday()),
        _ => Vec::new(),
    }
}

fn weeks(first_day: Weekday, days: u8, first_weekday: Weekday) -> Vec<Option<u8>> {
    let lead = (first_day as usize + 7 - first_weekday as usize) % 7;
    let mut cells: Vec<Option<u8>> = std::iter::repeat_n(None, lead).chain((1..=days).map(Some)).collect();
    while !cells.len().is_multiple_of(7) {
        cells.push(None);
    }
    cells
}

/// The numbers of a page in the scope's digits, without grouping.
struct Numbers<'a>(&'a Format);

impl Numbers<'_> {
    fn of(&self, n: i32) -> String {
        self.0.number_ungrouped(f64::from(n), 0)
    }
}

/// Which page the calendar shows, and the cell that has the keyboard (its day, month number or year, by the page).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct CalendarView {
    /// What the page lists: days, months or years.
    pub precision: DatePrecision,
    /// The page's year (a Year page: any year of it).
    pub year: i32,
    /// The page's month, 1-based.
    pub month: u8,
    /// The active cell's day, month number or year, by the page.
    pub active: i32,
    /// The Month and Year pages only move the Day page, in the display calendar (a Day-only picker), instead of
    /// choosing a Gregorian month or year.
    pub nav: bool,
    /// Focus moves to the active cell when the page next shows: set by a key that changed the page.
    pub land: bool,
}

impl CalendarView {
    /// The Gregorian date of a local day, `None` outside the four digits a value can hold.
    fn picked(dates: &DateFormat, local: LocalDate) -> Option<PickedDate> {
        dates.from_local(local).and_then(PickedDate::from_calendar_date)
    }

    /// The year number a value page adds to a value's Gregorian year: the display calendar's when its months are the
    /// Gregorian months (Buddhist: 543), else none, since a month or year of a calendar with other month starts is
    /// not a Gregorian month or year.
    fn frame_offset(dates: &DateFormat) -> i32 {
        dates.local_year_offset().unwrap_or(0)
    }

    /// Whether the page counts days, months and years of the display calendar: the Day page, and the navigation
    /// pages. Else it counts Gregorian ones (shifted by [`Self::frame_offset`]).
    fn local(&self) -> bool {
        self.precision == DatePrecision::Day || self.nav
    }

    /// The years a page can show, as the page counts them.
    fn year_range(local: bool, dates: &DateFormat) -> (i32, i32) {
        if local { dates.local_year_range().unwrap_or((0, LAST_YEAR)) } else { (Self::frame_offset(dates), LAST_YEAR + Self::frame_offset(dates)) }
    }

    /// `date`'s first day as a page counts it: year, month, day.
    fn coords(&self, date: PickedDate, dates: &DateFormat) -> Option<(i32, u8, u8)> {
        if self.local() {
            let local = dates.to_local(date.calendar_date()?)?;
            Some((local.year, local.month, local.day))
        } else {
            Some((date.year + Self::frame_offset(dates), date.month.unwrap_or(1), date.day.unwrap_or(1)))
        }
    }

    /// The view of a popup opening on `value`, else today, at the value's precision when it is offered, else days
    /// when offered, else the first offered.
    pub fn open(value: Option<PickedDate>, today: Option<PickedDate>, precisions: &[DatePrecision], dates: &DateFormat) -> CalendarView {
        let at = value.or(today).unwrap_or(PickedDate::year(1970));
        let fallback =
            if precisions.contains(&DatePrecision::Day) { DatePrecision::Day } else { precisions.first().copied().unwrap_or(DatePrecision::Day) };
        let precision = value.map(|v| v.precision()).filter(|p| precisions.contains(p)).unwrap_or(fallback);
        let nav = precision == DatePrecision::Day && precisions.iter().all(|p| *p == DatePrecision::Day);
        let mut view = CalendarView { precision, year: 0, month: 1, active: 0, nav, land: false };
        let (year, month, _) = view.coords(at, dates).unwrap_or((at.year, at.month.unwrap_or(1), 1));
        let (first, last) = Self::year_range(view.local(), dates);
        view.year = year.clamp(first, last);
        view.month = month.max(1);
        view.active = view.landing(value, today, dates);
        view
    }

    /// This view with the active cell on the value's, else today's, else the first of its page.
    #[must_use]
    pub fn landed(self, value: Option<PickedDate>, today: Option<PickedDate>, dates: &DateFormat) -> CalendarView {
        CalendarView { active: self.landing(value, today, dates), ..self }
    }

    /// This view on another precision's page, over the same day.
    #[must_use]
    pub fn switched(self, precision: DatePrecision, dates: &DateFormat) -> CalendarView {
        let (year, month) = match (self.precision, precision) {
            (DatePrecision::Day, DatePrecision::Day) => (self.year, self.month),
            (DatePrecision::Day, _) => match Self::picked(dates, LocalDate { year: self.year, month: self.month, day: 1 }) {
                Some(first) => (first.year + Self::frame_offset(dates), first.month.unwrap_or(1)),
                None => (self.year, self.month),
            },
            (_, DatePrecision::Day) => {
                let first = PickedDate::day(self.year - Self::frame_offset(dates), self.month, 1);
                first.calendar_date().and_then(|d| dates.to_local(d)).map_or((self.year, self.month), |l| (l.year, l.month))
            }
            _ => (self.year, self.month),
        };
        let (first, last) = Self::year_range(precision == DatePrecision::Day, dates);
        CalendarView { precision, year: year.clamp(first, last), month: month.max(1), nav: false, ..self }
    }

    /// The navigation page one level up from the Day page: Month, then Year.
    #[must_use]
    pub fn up(self, dates: &DateFormat, value: Option<PickedDate>, today: Option<PickedDate>) -> CalendarView {
        let view = match (self.nav, self.precision) {
            (true, DatePrecision::Day) => CalendarView { precision: DatePrecision::Month, ..self },
            (true, DatePrecision::Month) => CalendarView { precision: DatePrecision::Year, ..self },
            _ => self,
        };
        CalendarView { land: true, ..view.landed(value, today, dates) }
    }

    /// The view after choosing the cell `key` of a navigation page: a Year page's year opens its Month page, a Month
    /// page's month its Day page.
    #[must_use]
    pub fn entered(self, key: i32, dates: &DateFormat, value: Option<PickedDate>, today: Option<PickedDate>) -> CalendarView {
        let view = match self.precision {
            DatePrecision::Year => CalendarView { precision: DatePrecision::Month, year: key, ..self },
            DatePrecision::Month => CalendarView { precision: DatePrecision::Day, month: u8::try_from(key).unwrap_or(1), ..self },
            _ => self,
        };
        CalendarView { land: true, ..view.landed(value, today, dates) }
    }

    /// The first year of a Year page.
    fn first_year(&self) -> i32 {
        self.year.div_euclid(YEARS_PER_PAGE) * YEARS_PER_PAGE
    }

    /// The cell that has the keyboard when the page shows: the value's, else today's, else the first.
    fn landing(&self, value: Option<PickedDate>, today: Option<PickedDate>, dates: &DateFormat) -> i32 {
        let (_, last) = Self::year_range(self.local(), dates);
        let on_page = |date: PickedDate| {
            let (year, month, day) = self.coords(date, dates)?;
            match self.precision {
                DatePrecision::Day => {
                    (date.month.is_some() && year == self.year && month == self.month).then(|| i32::from(date.day.map_or(1, |_| day)))
                }
                DatePrecision::Month => (year == self.year).then_some(i32::from(month)),
                _ => (self.first_year()..self.first_year() + YEARS_PER_PAGE).contains(&year).then_some(year),
            }
        };
        value.and_then(on_page).or_else(|| today.and_then(on_page)).unwrap_or(match self.precision {
            DatePrecision::Day | DatePrecision::Month => 1,
            _ => self.first_year().min(last),
        })
    }

    /// The page before or after: a month, a year or twelve years, with the active cell kept at the same place.
    /// Paging stops at the first and last year rather than wrapping.
    #[must_use]
    pub fn paged(self, forward: bool, dates: &DateFormat) -> CalendarView {
        let sign = if forward { 1 } else { -1 };
        let (first, last) = Self::year_range(self.local(), dates);
        let (year, month) = match self.precision {
            DatePrecision::Day => {
                let months = i32::from(dates.local_months_in_year(self.year).max(1));
                let m = i32::from(self.month) - 1 + sign;
                if m < 0 {
                    let year = self.year.saturating_sub(1);
                    (year, dates.local_months_in_year(year).max(1))
                } else if m >= months {
                    (self.year.saturating_add(1), 1)
                } else {
                    (self.year, (m + 1) as u8)
                }
            }
            DatePrecision::Month => (self.year.saturating_add(sign), self.month),
            _ => (self.first_year().saturating_add(sign * YEARS_PER_PAGE), self.month),
        };
        if !(first..=last).contains(&year) {
            return self;
        }
        let mut view = CalendarView { year, month, ..self };
        view.active = match self.precision {
            DatePrecision::Day => self.active.min(i32::from(dates.local_days_in_month(year, month))),
            DatePrecision::Month => self.active,
            _ => (self.active + sign * YEARS_PER_PAGE).clamp(first, last),
        };
        view
    }

    /// The view after `mv` pressed on the cell `from`, when the grid of cells could not take it: Page Up and Page Down
    /// page; a step past the page's first or last row (Up, Down, or Back and Forward at its ends) goes on into the
    /// previous or next page of the same kind: on a Day page the neighbour month, a week or a day from `from`; on a
    /// Month page the neighbour year, at the mirrored cell; on a Year page the neighbour twelve years. The active
    /// cell lands there and focus follows. Else the view is unchanged.
    #[must_use]
    pub fn crossed(self, mv: NavMove, from: i32, dates: &DateFormat) -> CalendarView {
        let here = CalendarView { active: from, ..self };
        let row = if self.precision == DatePrecision::Day { DAY_STRIDE } else { PICK_STRIDE };
        let (forward, by) = match mv {
            NavMove::PageUp | NavMove::PageDown => {
                let paged = here.paged(mv == NavMove::PageDown, dates);
                return if paged == here { self } else { CalendarView { land: true, ..paged } };
            }
            NavMove::Back => (false, 1),
            NavMove::Up => (false, row),
            NavMove::Forward => (true, 1),
            NavMove::Down => (true, row),
            _ => return self,
        };
        let paged = here.paged(forward, dates);
        match self.precision {
            DatePrecision::Day => {
                if (paged.year, paged.month) == (self.year, self.month) {
                    return self;
                }
                let days_here = i32::from(dates.local_days_in_month(self.year, self.month));
                let days_there = i32::from(dates.local_days_in_month(paged.year, paged.month));
                let day = if forward { from + by - days_here } else { days_there + from - by };
                CalendarView { active: day.clamp(1, days_there.max(1)), land: true, ..paged }
            }
            DatePrecision::Month => {
                if paged.year == self.year {
                    return self;
                }
                let months = i32::from(dates.local_months_in_year(paged.year).max(1));
                let column = (from - 1).rem_euclid(PICK_STRIDE);
                let month = match (forward, by == 1) {
                    (true, true) => 1,
                    (false, true) => months,
                    (true, false) => column + 1,
                    (false, false) => column + 1 + (months - 1 - column) / PICK_STRIDE * PICK_STRIDE,
                };
                CalendarView { active: month.clamp(1, months), land: true, ..paged }
            }
            _ => {
                if paged.first_year() == self.first_year() {
                    return self;
                }
                let (first, last) = Self::year_range(self.local(), dates);
                let step = if forward { by } else { -by };
                CalendarView { active: (from + step).clamp(first, last), land: true, ..paged }
            }
        }
    }

    /// The title over the page.
    fn title(&self, numbers: &Numbers<'_>, dates: &DateFormat) -> String {
        match self.precision {
            DatePrecision::Day => dates.local_year_month(self.year, self.month),
            DatePrecision::Month => numbers.of(self.year),
            _ => {
                let first = self.first_year();
                let last = (first + YEARS_PER_PAGE - 1).min(Self::year_range(self.local(), dates).1);
                format!("{}\u{2013}{}", numbers.of(first), numbers.of(last))
            }
        }
    }
}

/// One cell of a page.
struct Cell {
    /// The day, the month number or the year.
    key: i32,
    /// What choosing it sets; a navigation cell's first day.
    date: PickedDate,
    /// The first and last Gregorian day it covers.
    span: (PickedDate, PickedDate),
    /// Whether choosing it only moves the page.
    nav: bool,
    text: String,
    /// The accessible name; empty unless the page was built for the access tree.
    name: String,
}

/// A page's cells in reading order; `None` is the blank before the 1st and after the last day.
struct Page {
    cells: Vec<Option<Cell>>,
    columns: usize,
}

impl Page {
    fn of(view: &CalendarView, dates: &DateFormat, numbers: &Numbers<'_>, named: bool) -> Page {
        let long = |date: PickedDate| match date.calendar_date() {
            Some(day) => dates.format(DateTime { date: day, hour: 0, minute: 0, second: 0 }, DateStyle { date: Some(DateLength::Long), time: None }),
            None => date.iso(),
        };
        let named_as = |name: &dyn Fn() -> String| if named { name() } else { String::new() };
        let cell = |key: i32, date: PickedDate, text: String, name: String| Cell {
            key,
            date,
            span: (date.first_day(), date.last_day()),
            nav: false,
            text,
            name,
        };
        let offset = if view.local() { 0 } else { CalendarView::frame_offset(dates) };
        let (first, last) = CalendarView::year_range(view.local(), dates);
        // A local month or year as the Gregorian days it covers; the ends of the range are clamped.
        let span_of = |year: i32, first_month: u8, last_month: u8| {
            let start = CalendarView::picked(dates, LocalDate { year, month: first_month, day: 1 }).unwrap_or(PickedDate::day(0, 1, 1));
            let end = CalendarView::picked(dates, LocalDate { year, month: last_month, day: dates.local_days_in_month(year, last_month) })
                .unwrap_or(PickedDate::day(LAST_YEAR, 12, 31));
            (start, end)
        };
        match (view.precision, view.nav) {
            (DatePrecision::Day, _) => Page {
                columns: DAY_COLUMNS,
                cells: local_month_grid(dates, view.year, view.month)
                    .into_iter()
                    .map(|day| {
                        let d = day?;
                        let date = CalendarView::picked(dates, LocalDate { year: view.year, month: view.month, day: d })?;
                        Some(cell(i32::from(d), date, numbers.of(i32::from(d)), named_as(&|| long(date))))
                    })
                    .collect(),
            },
            (DatePrecision::Month, true) => Page {
                columns: PICK_COLUMNS,
                cells: (1..=dates.local_months_in_year(view.year))
                    .map(|m| {
                        let span = span_of(view.year, m, m);
                        Some(Cell {
                            key: i32::from(m),
                            date: span.0,
                            span,
                            nav: true,
                            text: dates.local_month_name(m, NameLength::Abbreviated),
                            name: named_as(&|| dates.local_year_month(view.year, m)),
                        })
                    })
                    .collect(),
            },
            (DatePrecision::Month, false) => Page {
                columns: PICK_COLUMNS,
                cells: (1..=12u8)
                    .map(|m| {
                        let date = PickedDate::month(view.year - offset, m);
                        let name = || if offset == 0 { dates.year_month(i64::from(view.year), m) } else { dates.local_year_month(view.year, m) };
                        Some(cell(i32::from(m), date, dates.month_name(m, NameLength::Abbreviated), named_as(&name)))
                    })
                    .collect(),
            },
            (_, true) => Page {
                columns: PICK_COLUMNS,
                cells: (view.first_year()..view.first_year() + YEARS_PER_PAGE)
                    .map(|y| {
                        (first..=last).contains(&y).then(|| {
                            let span = span_of(y, 1, dates.local_months_in_year(y));
                            Cell { key: y, date: span.0, span, nav: true, text: numbers.of(y), name: named_as(&|| numbers.of(y)) }
                        })
                    })
                    .collect(),
            },
            (_, false) => Page {
                columns: PICK_COLUMNS,
                cells: (view.first_year()..view.first_year() + YEARS_PER_PAGE)
                    .map(|y| (first..=last).contains(&y).then(|| cell(y, PickedDate::year(y - offset), numbers.of(y), named_as(&|| numbers.of(y)))))
                    .collect(),
            },
        }
    }

    /// The position of the cell with `key`.
    fn position(&self, key: i32) -> Option<usize> {
        self.cells.iter().position(|c| c.as_ref().is_some_and(|c| c.key == key))
    }

    fn first(&self) -> usize {
        self.cells.iter().position(Option::is_some).unwrap_or(0)
    }

    fn rows(&self) -> usize {
        self.cells.len().div_ceil(self.columns)
    }
}

/// The part of the cell `key`.
fn cell_part(key: i32) -> PartRef {
    DAY.at(u64::from(key.unsigned_abs()))
}

/// The cell a part belongs to.
fn cell_of(part: PartRef) -> Option<i32> {
    (part.key == DAY).then_some(part.index).flatten().and_then(|index| i32::try_from(index).ok())
}

/// The style of a calendar: the sizes of a page and the looks of its text and cells.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct CalendarStyle {
    /// The padding around the page, and the least size.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// The page title. Its strip keeps its height under a larger role.
    #[style(text)]
    pub title: TextLook,
    /// The weekday names. Their row stays `cell` high under a larger role.
    #[style(text)]
    pub weekday: TextLook,
    /// A cell's text. The cell stays as large as `cell` says under a larger role.
    #[style(text)]
    pub text: TextLook,
    /// The text of a cell outside the bounds: the faint ink of the theme's pair table. The cell keeps its size, as under
    /// `text`.
    #[style(text)]
    pub unavailable: TextLook,
    /// The fill of a cell: clear, the hover fill, and the selection fill with its hover shade for the value's cell.
    pub fill: Stateful<StyleColor>,
    /// The ring around the cell that holds today.
    pub today: StyleColor,
    /// The corners of a cell's fill and of the ring around today: `shape.radius.control`.
    pub radius: CornerRadius,
    /// The height of a cell and of the row of weekday names, and a cell's least width.
    pub cell: f32,
    /// Between neighbouring cells, and between the title strip, the weekday names and the cells.
    pub gap: f32,
    /// The height of the title strip, and the side of its previous and next buttons: `size.control.md`.
    pub strip: f32,
}

impl CalendarStyle {
    /// The width of seven cells and the gaps between them.
    fn week(&self) -> f32 {
        7.0 * self.cell + 6.0 * self.gap
    }
}

/// What a calendar reports this pass.
#[derive(Debug)]
#[non_exhaustive]
pub struct CalendarOutput {
    /// The calendar's response.
    pub response: Response,
    /// The day, month or year the user chose, as the value it sets; a cell of a navigation page only moves the view.
    pub picked: Option<PickedDate>,
    /// The enabled cell under the pointer.
    pub hovered: Option<PickedDate>,
    /// The view after this pass's keys, paging and navigation, when it moved.
    pub moved: Option<CalendarView>,
}

impl Outcome for CalendarOutput {
    type Value = crate::contract::NoValue;

    fn response(&self) -> &Response {
        &self.response
    }

    #[cfg(feature = "testing")]
    fn story_facts(&self) -> crate::testing::StoryOutput {
        Outcome::story_facts(&self.response)
    }
}

/// The page of a date picker's popover. The host owns the [`CalendarView`] and applies `moved`.
#[derive(crate::contract::Component, crate::contract::Props)]
pub struct Calendar {
    #[common]
    common: Common,
    view: CalendarView,
    value: Option<PickedDate>,
    /// The earliest value allowed: a cell is allowed when any of its days is in range.
    #[prop]
    min: Option<PickedDate>,
    /// The latest value allowed.
    #[prop]
    max: Option<PickedDate>,
    /// The day that carries the ring.
    #[prop]
    today: Option<PickedDate>,
    /// The day the weeks start on; the locale's when not set.
    #[prop]
    first_weekday: Option<Weekday>,
    picked: Option<PickedDate>,
    hovered: Option<PickedDate>,
    moved: Option<CalendarView>,
    /// The heights of the title, weekday and cell text, measured for centring.
    lines: Lines,
    /// The room beyond the style's sizes that its text takes.
    grown: Grown,
}

impl Calendar {
    /// The page of `view` named `label`, with the cell of `value` selected.
    pub fn new(label: impl Into<crate::runtime::env::Label>, view: CalendarView, value: Option<PickedDate>) -> Self {
        Calendar {
            common: Common::new(),
            view,
            value,
            min: None,
            max: None,
            today: None,
            first_weekday: None,
            picked: None,
            hovered: None,
            moved: None,
            lines: Lines::default(),
            grown: Grown::default(),
        }
        .label(label)
    }

    /// The scope's dates, with this calendar's first weekday when it sets one.
    fn dates(&self, env: &EnvView<'_>) -> Arc<DateFormat> {
        match self.first_weekday {
            Some(day) => Arc::new((*env.dates()).clone().with_first_weekday(day)),
            None => env.dates(),
        }
    }

    /// Whether any day of the cell lies within the bounds.
    fn permitted(&self, cell: &Cell) -> bool {
        self.min.is_none_or(|m| cell.span.1.day_key() >= m.first_day().day_key())
            && self.max.is_none_or(|m| cell.span.0.day_key() <= m.last_day().day_key())
    }

    /// Whether the value is the cell's, or for a navigation cell falls within it.
    fn holds_value(&self, cell: &Cell) -> bool {
        if cell.nav {
            self.value.is_some_and(|c| (cell.span.0.day_key()..=cell.span.1.day_key()).contains(&c.first_day().day_key()))
        } else {
            self.value == Some(cell.date)
        }
    }

    /// What today is: the prop, else the day the host supplied.
    fn current_day(&self, env: &EnvView<'_>) -> Option<PickedDate> {
        self.today.or_else(|| env.today().and_then(PickedDate::from_calendar_date))
    }

    fn holds_today(today: Option<PickedDate>, cell: &Cell) -> bool {
        today.is_some_and(|t| (cell.span.0.day_key()..=cell.span.1.day_key()).contains(&t.first_day().day_key()))
    }

    /// Whether the title is a button that goes up a level.
    fn title_goes_up(&self) -> bool {
        self.view.nav && self.view.precision != DatePrecision::Year
    }

    /// The widest title the page shows at the current type scale: across the months of the page's year on a Day page,
    /// so the header keeps its width while the month changes.
    fn title_width(&self, cx: &MeasureCx<'_, Self>) -> f32 {
        let dates = self.dates(&cx.env);
        let numbers = Numbers(cx.env.format());
        let width = |title: String| cx.layout(&TextRun::new(title).look(&cx.style.title)).size().x;
        match self.view.precision {
            DatePrecision::Day => (1..=dates.local_months_in_year(self.view.year).max(1))
                .map(|month| width(dates.local_year_month(self.view.year, month)))
                .fold(0.0, f32::max),
            _ => width(self.view.title(&numbers, &dates)),
        }
    }

    fn measure_lines(&mut self, cx: &MeasureCx<'_, Self>) {
        let style = cx.style;
        let line = |look: &TextLook| cx.layout(&TextRun::new("0").look(look)).size().y;
        self.lines =
            Lines { title: line(&style.title), weekday: line(&style.weekday), text: line(&style.text), unavailable: line(&style.unavailable) };
        // The style's sizes hold text in the page's own roles, so only what a look adds to its role's text grows them.
        let widest = |samples: &[String], set: &dyn Fn(TextRun<'static>) -> TextRun<'static>| {
            samples.iter().map(|sample| cx.layout(&set(TextRun::new(sample.clone()))).size()).fold(Vec2::ZERO, Vec2::max)
        };
        let added = |samples: &[String], look: &TextLook, role: TypeRole| {
            if look.layout_key() == TextLook::new(role, look.color.clone()).layout_key() {
                return Vec2::ZERO;
            }
            (widest(samples, &|run| run.look(look)) - widest(samples, &|run| run.role(role))).max(Vec2::ZERO)
        };
        let dates = self.dates(&cx.env);
        let names: Vec<String> = Weekday::ALL.iter().map(|day| dates.weekday_name(*day, NameLength::Short)).collect();
        let day = [String::from(WIDEST_DAY)];
        let title = added(&day, &style.title, TITLE_ROLE);
        let weekday = added(&names, &style.weekday, WEEKDAY_ROLE);
        let cell = added(&day, &style.text, TEXT_ROLE).max(added(&day, &style.unavailable, TEXT_ROLE));
        self.grown = Grown { strip: title.y, weekday: weekday.y, cell: cell.y, column: weekday.x.max(cell.x) };
    }
}

/// The roles of the page title, the weekday names and the cells' text.
const TITLE_ROLE: TypeRole = TypeRole::BodyStrong;
const WEEKDAY_ROLE: TypeRole = TypeRole::Caption;
const TEXT_ROLE: TypeRole = TypeRole::Body;

/// A day as wide as any.
const WIDEST_DAY: &str = "00";

/// The heights of a page's lines of text.
#[derive(Clone, Copy, Debug, Default)]
struct Lines {
    title: f32,
    weekday: f32,
    text: f32,
    unavailable: f32,
}

/// The room a page's text takes beyond the sizes of its style.
#[derive(Clone, Copy, Debug, Default)]
struct Grown {
    /// Added to the height of the title strip.
    strip: f32,
    /// Added to the height of the weekday row.
    weekday: f32,
    /// Added to a cell's height.
    cell: f32,
    /// Added to a column's least width.
    column: f32,
}

/// Where the page's pieces sit inside a rect.
struct Geometry {
    previous: Rect,
    next: Rect,
    title: Rect,
    weekdays: Option<Rect>,
    top: f32,
    min_x: f32,
    max_x: f32,
    cell: f32,
    gap: f32,
    columns: usize,
    rtl: bool,
}

impl Geometry {
    fn of(rect: Rect, style: &CalendarStyle, grown: Grown, rtl: bool, view: &CalendarView, columns: usize) -> Geometry {
        let strip = Rect::from_min_size(rect.min, vec2(rect.width(), style.strip + grown.strip));
        let (previous, rest) = Flow::new(strip, rtl).take_start(style.strip);
        let (next, rest) = rest.take_end(style.strip);
        let below = strip.max.y + style.gap;
        let (weekdays, top) = if view.precision == DatePrecision::Day {
            let height = style.cell + grown.weekday;
            let row = Rect::from_min_size(egui::pos2(rect.min.x, below), vec2(rect.width(), height));
            (Some(row), below + height + style.gap)
        } else {
            (None, below)
        };
        // The buttons keep their own height in a strip a larger title makes taller.
        let button = |slot: Rect| slot.shrink2(vec2(0.0, grown.strip / 2.0));
        Geometry {
            previous: button(previous),
            next: button(next),
            title: rest.rect(),
            weekdays,
            top,
            min_x: rect.min.x,
            max_x: rect.max.x,
            cell: style.cell + grown.cell,
            gap: style.gap,
            columns,
            rtl,
        }
    }

    fn width(&self) -> f32 {
        (self.max_x - self.min_x - (self.columns - 1) as f32 * self.gap) / self.columns as f32
    }

    fn column(&self, column: usize) -> Rect {
        let width = self.width();
        let at = column as f32 * (width + self.gap);
        let (a, b) = if self.rtl { (self.max_x - at - width, self.max_x - at) } else { (self.min_x + at, self.min_x + at + width) };
        Rect::from_min_max(egui::pos2(a, 0.0), egui::pos2(b, 0.0))
    }

    /// The rect of the cell at `index` in reading order.
    fn cell(&self, index: usize) -> Rect {
        let (row, column) = (index / self.columns, index % self.columns);
        let x = self.column(column);
        let y = self.top + row as f32 * (self.cell + self.gap);
        Rect::from_min_max(egui::pos2(x.min.x, y), egui::pos2(x.max.x, y + self.cell))
    }
}

impl Component for Calendar {
    const ROLE: Role = Role::GRID;
    const OVERLAYS: bool = false;
    const KEYS: KeyUse = KeyUse::of(crate::contract::Input::Pointer).with_keep(KeepKeys::BlockArrows);
    type Style = CalendarStyle;
    type Output = CalendarOutput;

    fn style(cx: &StyleCx<'_>, _: CalendarStyleKey) -> CalendarStyle {
        let colors = &cx.tokens.color;
        let (cell, gap) = (cx.tokens.size.control.sm, cx.tokens.space.gap.tight);
        let ink = |color| TextLook::new(TEXT_ROLE, Stateful::new(color));
        CalendarStyle {
            metrics: Metrics::new(),
            focus: cx.focus_look(),
            title: TextLook::new(TITLE_ROLE, Stateful::new(cx.ink(Ink::OnPanel))),
            weekday: TextLook::new(WEEKDAY_ROLE, Stateful::new(cx.color(colors.text.muted))),
            text: {
                let ink = cx.ink(Ink::OnPanel);
                TextLook::new(TEXT_ROLE, Stateful::new(ink).off(States::new(ink, ink, ink, cx.color(colors.text.disabled))))
            },
            unavailable: ink(cx.color(colors.text.faint)),
            fill: {
                let clear = cx.color(Rgba::TRANSPARENT);
                let (hover, selected) = (cx.color(colors.state.hover), cx.color(colors.state.selected_hover));
                Stateful::new(clear).off(States::new(clear, hover, hover, clear)).on(States::new(
                    cx.color(colors.state.selected),
                    selected,
                    selected,
                    clear,
                ))
            },
            today: cx.color(colors.accent.indicator),
            radius: UiTokens::corner(cx.tokens.shape.radius.control),
            cell,
            gap,
            strip: cx.tokens.size.control.md,
        }
    }

    /// The page is as wide as seven cells, or as the widest title with its two buttons; its height is a strip, a
    /// weekday row and six rows of cells.
    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        self.measure_lines(cx);
        let (style, grown) = (cx.style, self.grown);
        let columns = style.week() + DAY_COLUMNS as f32 * grown.column;
        let width = columns.max(self.title_width(cx) + 2.0 * style.strip);
        let (strip, weekday, cell) = (style.strip + grown.strip, style.cell + grown.weekday, style.cell + grown.cell);
        Vec2::new(width, strip + style.gap + weekday + style.gap + ROWS as f32 * (cell + style.gap))
    }

    fn sense(&self) -> Sense {
        Sense::HOVER
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        self.measure_lines(cx);
        let dates = self.dates(&cx.env);
        let numbers = Numbers(cx.env.format());
        let page = Page::of(&self.view, &dates, &numbers, false);
        let geometry = Geometry::of(cx.content_rect, cx.style, self.grown, cx.flow.is_rtl(), &self.view, page.columns);
        for (at, cell) in page.cells.iter().enumerate() {
            let Some(cell) = cell else { continue };
            let sense = if self.permitted(cell) { Sense::CLICK | Sense::FOCUS } else { Sense::FOCUS };
            let part = cx.part(cell_part(cell.key), geometry.cell(at)).sense(sense).focusable();
            let part = if self.holds_value(cell) { part.flags(Flags::SELECTED) } else { part };
            if cell.key == self.view.active {
                part.selected();
            }
        }
        cx.roving(Roving::new(NavShape::wrapped_grid(page.columns)).first_column(page.first() % page.columns).hands_back());
        cx.part(PREVIOUS, geometry.previous).sense(Sense::CLICK).pointer_only("Page Up shows the previous page");
        cx.part(NEXT, geometry.next).sense(Sense::CLICK).pointer_only("Page Down shows the next page");
        if self.title_goes_up() {
            cx.part(TITLE, geometry.title).sense(Sense::CLICK).pointer_only("Ctrl+Up goes up a level");
        }
    }

    /// Arrows, Home and End move focus over the cells; a move past the grid, Page Up and Page Down change the page; a
    /// click, Enter or Space on a cell picks it, or on a navigation cell opens it; the buttons and the title page.
    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let dates = self.dates(&cx.env);
        let format = cx.env.format();
        let today = self.current_day(&cx.env);
        let page = Page::of(&self.view, &dates, &Numbers(format), false);
        let mut view = self.view;
        if view.land {
            if cx.is_focused() && page.position(view.active).is_some() {
                cx.focus_part(cell_part(view.active));
            }
            view.land = false;
        }
        let mut from = cx.active_part().and_then(cell_of).unwrap_or(view.active);
        while let Some((mv, _)) = cx.intents().take_move() {
            view = view.crossed(mv, from, &dates);
            from = view.active;
        }
        for cell in page.cells.iter().flatten() {
            let part = cell_part(cell.key);
            if !self.permitted(cell) {
                continue;
            }
            if cx.part_activated(part).is_some() {
                if cell.nav {
                    view = view.entered(cell.key, &dates, self.value, today);
                } else {
                    self.picked = Some(cell.date);
                }
            }
            if !cell.nav && cx.part(part).hovered {
                self.hovered = Some(cell.date);
            }
        }
        if cx.part_activated(PREVIOUS).is_some() {
            view = view.paged(false, &dates);
        }
        if cx.part_activated(NEXT).is_some() {
            view = view.paged(true, &dates);
        }
        if self.title_goes_up() {
            if cx.part_activated(TITLE).is_some() || cx.take_claimed(UP_A_LEVEL) {
                view = view.up(&dates, self.value, today);
            }
            cx.claim(UP_A_LEVEL);
        }
        self.moved = (view != self.view).then_some(view);
    }

    /// The grid's size, its cells with their places, and the title's button.
    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let dates = self.dates(&cx.env);
        let numbers = Numbers(cx.env.format());
        let page = Page::of(&self.view, &dates, &numbers, true);
        access.grid(GridPlace::grid(page.rows(), page.columns));
        for (at, cell) in page.cells.iter().enumerate() {
            let Some(cell) = cell else { continue };
            let node = access.node(cell_part(cell.key), Role::GRID_CELL);
            node.name = Name::Text(cell.name.clone());
            node.grid = GridPlace::cell(at / page.columns, at % page.columns);
        }
        access.node(PREVIOUS, Role::BUTTON);
        access.node(NEXT, Role::BUTTON);
        if self.title_goes_up() {
            let node = access.node(TITLE, Role::BUTTON);
            node.name = Name::Text(self.view.title(&numbers, &dates));
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let words = cx.words::<PickerWords>();
        ui.face(PREVIOUS, IconButton::new(IconId::new(PREVIOUS_ICON)).label(words.date_previous.clone()));
        ui.face(NEXT, IconButton::new(IconId::new(NEXT_ICON)).label(words.date_next.clone()));
        let dates: Arc<DateFormat> = self.dates(&cx.env);
        let today = self.current_day(&cx.env);
        let numbers = Numbers(cx.env.format());
        let page = Page::of(&self.view, &dates, &numbers, false);
        let style = cx.style;
        let geometry = Geometry::of(cx.content_rect, style, self.grown, cx.flow.is_rtl(), &self.view, page.columns);
        let draw = ui.draw();
        let centred = |rect: Rect, text: &str, look: &TextLook, line: f32| {
            let at = Rect::from_center_size(rect.center(), vec2(rect.width(), line));
            draw.text(at, &TextRun::new(text).look(look).color(cx.resolve(&look.color)).align(HAlign::Center));
        };
        centred(geometry.title, &self.view.title(&numbers, &dates), &style.title, self.lines.title);
        if let Some(row) = geometry.weekdays {
            let first = dates.first_weekday() as usize;
            for column in 0..DAY_COLUMNS {
                let name = dates.weekday_name(Weekday::ALL[(first + column) % 7], NameLength::Short);
                let x = geometry.column(column);
                centred(
                    Rect::from_min_max(egui::pos2(x.min.x, row.min.y), egui::pos2(x.max.x, row.max.y)),
                    &name,
                    &style.weekday,
                    self.lines.weekday,
                );
            }
        }
        for (at, cell) in page.cells.iter().enumerate() {
            let Some(cell) = cell else { continue };
            let rect = geometry.cell(at);
            let permitted = self.permitted(cell);
            let shape = PaintShape::Rect(rect, style.radius);
            if permitted {
                draw.fill(&shape, cx.resolve_part(cell_part(cell.key), &style.fill));
            }
            let off = StateSet::new(State::Disabled, Flags::empty(), StateMix::REST);
            let enabled = cx.resolved.enabled;
            if Self::holds_today(today, cell) {
                // The ring around today is broken too on a day that cannot be picked.
                if (permitted && enabled) || !draw.disabled_outline_in(rect, style.radius, &off, style.today) {
                    draw.stroke(&shape, StrokeWidth::Thin, style.today);
                }
            } else if !permitted && enabled {
                draw.disabled_outline(rect, style.radius, &off);
            }
            let (look, line) = if permitted { (&style.text, self.lines.text) } else { (&style.unavailable, self.lines.unavailable) };
            centred(rect, &cell.text, look, line);
        }
        // One outline around a disabled calendar stands for its buttons and days, which draw none.
        draw.disabled_outline(cx.rect, CornerRadius::ZERO, cx.state());
    }

    fn finish(self, cx: Cx<'_, Self>) -> CalendarOutput {
        CalendarOutput { response: cx.response.clone(), picked: self.picked, hovered: self.hovered, moved: self.moved }
    }
}
