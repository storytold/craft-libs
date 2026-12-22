//! What traps do to a page's plates. `trap_model` checks the exact pixels.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use craft_prepress::trap::{EndStyle, ImagePlacement, JoinStyle, TrapStats};
use craft_prepress::{Process, TrapArea, TrapError, TrapInk, TrapInkType, TrapJob, TrapSettings, Trapper, trap_width};

const C: usize = 0;
const M: usize = 1;
const Y: usize = 2;
const K: usize = 3;

const PAPER: [u8; 4] = [0; 4];
const CYAN: [u8; 4] = [255, 0, 0, 0];
const MAGENTA: [u8; 4] = [0, 255, 0, 0];
const YELLOW: [u8; 4] = [0, 0, 255, 0];
const BLACK: [u8; 4] = [0, 0, 0, 255];

fn process_inks() -> Vec<TrapInk> {
    Process::ALL.iter().map(|p| TrapInk { density: p.neutral_density(), ink_type: TrapInkType::Normal, order: p.index() as u16 }).collect()
}

fn widths(width: u32, black_width: u32) -> TrapSettings {
    TrapSettings { width, black_width, ..TrapSettings::default() }
}

struct Page {
    width: u32,
    height: u32,
    planes: Vec<Vec<u8>>,
}

impl Page {
    fn new(width: u32, height: u32, color: impl Fn(u32, u32) -> [u8; 4]) -> Self {
        let colors: Vec<[u8; 4]> = (0..height).flat_map(|y| (0..width).map(move |x| (x, y))).map(|(x, y)| color(x, y)).collect();
        Self { width, height, planes: (0..4).map(|i| colors.iter().map(|c| c[i]).collect()).collect() }
    }

    fn job(&self, settings: TrapSettings) -> TrapJob {
        let mut job = TrapJob::new(self.width, self.height, process_inks());
        job.areas.push(TrapArea { x0: 0, y0: 0, x1: self.width, y1: self.height, settings: Some(settings) });
        job
    }

    fn trap(&self, settings: TrapSettings) -> (Self, TrapStats) {
        self.trap_labeled(settings, None)
    }

    fn trap_labeled(&self, settings: TrapSettings, labels: Option<&[u16]>) -> (Self, TrapStats) {
        let (planes, stats) = self.run(self.job(settings), self.height, labels);
        (Self { width: self.width, height: self.height, planes }, stats[0])
    }

    /// Traps the page in bands of `rows`.
    fn run(&self, job: TrapJob, rows: u32, labels: Option<&[u16]>) -> (Vec<Vec<u8>>, Vec<TrapStats>) {
        let mut trapper = Trapper::new(job).unwrap();
        let mut joined = vec![Vec::new(); 4];
        let band = (rows * self.width) as usize;
        for start in (0..(self.width * self.height) as usize).step_by(band) {
            let part = start..(start + band).min((self.width * self.height) as usize);
            let planes: Vec<&[u8]> = self.planes.iter().map(|p| &p[part.clone()]).collect();
            let trapped = trapper.push(&planes, labels.map(|l| &l[part.clone()])).unwrap();
            for (plane, rows) in joined.iter_mut().zip(trapped.planes) {
                plane.extend(rows);
            }
        }
        (joined, trapper.finish().unwrap())
    }

    /// Row `y` of plate `ink`.
    fn row(&self, ink: usize, y: u32) -> &[u8] {
        &self.planes[ink][(y * self.width) as usize..][..self.width as usize]
    }

    fn inked(&self, ink: usize) -> usize {
        self.planes[ink].iter().filter(|t| **t > 0).count()
    }
}

/// `left` up to column 10, `right` from there to column 20.
fn halves(left: [u8; 4], right: [u8; 4]) -> Page {
    Page::new(20, 5, |x, _| if x < 10 { left } else { right })
}

/// The columns of the middle row where plate `ink` changed.
fn changed(before: &Page, after: &Page, ink: usize) -> Vec<usize> {
    (0..before.width as usize).filter(|x| before.row(ink, 2)[*x] != after.row(ink, 2)[*x]).collect()
}

#[test]
fn the_lighter_color_spreads_into_the_darker_on_either_side() {
    for (left, right, strip) in [(YELLOW, CYAN, [10, 11]), (CYAN, YELLOW, [8, 9])] {
        let page = halves(left, right);
        let (trapped, _) = page.trap(widths(2, 4));
        assert_eq!(changed(&page, &trapped, Y), strip);
        assert_eq!(trapped.planes[C], page.planes[C], "the darker color keeps its outline");
    }
}

#[test]
fn colors_that_share_a_strong_ink_or_add_one_ink_need_no_trap() {
    for (left, right) in [([255, 128, 0, 0], [255, 0, 128, 0]), (CYAN, [255, 255, 0, 0]), (PAPER, CYAN)] {
        let page = halves(left, right);
        let (trapped, stats) = page.trap(widths(2, 4));
        assert_eq!(trapped.planes, page.planes);
        assert!(stats.edges > 0 && stats.traps == 0, "{stats:?}");
    }
}

#[test]
fn colors_of_similar_density_share_the_trap() {
    let mut job = halves(CYAN, MAGENTA).job(widths(2, 2));
    let page = halves(CYAN, MAGENTA);
    let (planes, _) = page.run(job.clone(), 5, None);
    let centered = Page { planes, ..halves(CYAN, MAGENTA) };
    assert_eq!((changed(&page, &centered, C), changed(&page, &centered, M)), (vec![10], vec![9]));

    job.areas[0].settings.as_mut().unwrap().sliding = 1.0;
    let (planes, _) = page.run(job, 5, None);
    let spread = Page { planes, ..halves(CYAN, MAGENTA) };
    assert_eq!((changed(&page, &spread, C), changed(&page, &spread, M)), (vec![10, 11], vec![]));
}

#[test]
fn a_lighter_trap_adds_less_ink() {
    let page = halves(YELLOW, CYAN);
    let tint = |reduction| page.trap(TrapSettings { reduction, ..widths(2, 2) }).0.row(Y, 2)[10];
    assert!(tint(0.0) == 0 && tint(0.0) < tint(0.5) && tint(0.5) < tint(1.0));
}

#[test]
fn black_takes_its_own_width_and_holds_back_its_support_inks() {
    let page = halves(CYAN, BLACK);
    let (trapped, _) = page.trap(widths(2, 4));
    assert_eq!(changed(&page, &trapped, C), [10, 11, 12, 13]);
    assert_eq!(trapped.planes[K], page.planes[K]);
    let (denser, _) = page.trap(TrapSettings { black_density: 2.0, ..widths(2, 4) });
    assert_eq!(changed(&page, &denser, C), [10, 11], "black is an ordinary ink below the density");

    let rich = halves(PAPER, [153, 102, 102, 255]);
    let (trapped, _) = rich.trap(widths(2, 4));
    for ink in [C, M, Y] {
        assert_eq!(changed(&rich, &trapped, ink), [10, 11, 12, 13]);
        assert_eq!(trapped.row(ink, 2)[10], 0);
    }
    assert_eq!(trapped.planes[K], rich.planes[K]);
}

#[test]
fn a_thin_line_is_covered_by_half_at_most() {
    for (thick, strip) in [(8, 4), (5, 2), (1, 0)] {
        let page = Page::new(30, 5, |x, _| {
            if x < 10 {
                YELLOW
            } else if x < 10 + thick {
                BLACK
            } else {
                CYAN
            }
        });
        let (trapped, stats) = page.trap(widths(2, 12));
        assert_eq!(changed(&page, &trapped, Y), (10..10 + strip).collect::<Vec<_>>());
        assert_eq!(changed(&page, &trapped, C).len(), strip);
        assert_eq!(stats.thin_skipped > 0, strip == 0);
    }
}

#[test]
fn blended_edges_trap_like_sharp_ones() {
    // Two shapes painted side by side with half-covered pixels at the seam. Paper shows through there, so
    // the magenta both share dips.
    let page = Page::new(21, 5, |x, _| match x {
        0..10 => [0, 64, 255, 0],
        10 => [128, 48, 64, 0],
        _ => [255, 64, 0, 0],
    });
    let (trapped, stats) = page.trap(widths(3, 3));
    assert!(stats.traps > 0);
    let yellow = trapped.row(Y, 2);
    assert!(yellow[..13].iter().all(|t| *t == 255), "no gap at the seam: {yellow:?}");
    assert!(yellow[14..].iter().all(|t| *t == 0));

    let ramp = Page::new(200, 5, |x, _| [255 - x as u8, 0, x as u8, 0]);
    let (trapped, stats) = ramp.trap(widths(3, 3));
    assert_eq!((trapped.planes, stats), (ramp.planes, TrapStats::default()), "a gradient has no edges");
}

#[test]
fn joins_and_ends_shape_the_trap() {
    let square = Page::new(40, 40, |x, y| if (12..28).contains(&x) && (12..28).contains(&y) { YELLOW } else { CYAN });
    let area = |join| square.trap(TrapSettings { join, ..widths(6, 6) }).0.inked(Y);
    assert!(area(JoinStyle::Miter) > area(JoinStyle::Round) && area(JoinStyle::Round) > area(JoinStyle::Bevel));
    let miter = square.trap(widths(6, 6)).0;
    assert_eq!(miter.inked(Y), 28 * 28, "a mitered square stays a square");

    // A triangle whose tip touches the line between two darker colors.
    let tip = Page::new(40, 40, |x, y| {
        if y > 15 && x.abs_diff(20) <= y - 16 {
            YELLOW
        } else if x < 20 {
            CYAN
        } else {
            MAGENTA
        }
    });
    let trapped = |end| tip.trap(TrapSettings { end, ..widths(4, 4) }).0;
    let (miter, overlap) = (trapped(EndStyle::Miter), trapped(EndStyle::Overlap));
    assert!(overlap.inked(Y) > miter.inked(Y));
    let above = overlap.row(Y, 14);
    assert!(above[19] > 0 && above[20] > 0, "yellow reaches both darker colors above the tip");
}

#[test]
fn images_trap_by_their_own_settings() {
    // A cyan image right of a yellow object.
    let page = halves(YELLOW, CYAN);
    let labels: Vec<u16> = (0..100).map(|i| u16::from(i % 20 >= 10)).collect();
    let strips = |placement| {
        let (trapped, _) = page.trap_labeled(TrapSettings { placement, ..widths(2, 2) }, Some(&labels));
        (changed(&page, &trapped, Y), changed(&page, &trapped, C))
    };
    assert_eq!(strips(ImagePlacement::Center), (vec![10], vec![9]));
    assert_eq!(strips(ImagePlacement::Choke), (vec![10, 11], vec![]));
    assert_eq!(strips(ImagePlacement::Spread), (vec![], vec![8, 9]));
    assert_eq!(strips(ImagePlacement::NeutralDensity), (vec![10, 11], vec![]));

    let whole = vec![1; 100];
    let photo = |images_internally| page.trap_labeled(TrapSettings { images_internally, ..widths(2, 2) }, Some(&whole)).1;
    assert!(photo(false).traps == 0 && photo(false).image_edges_skipped > 0);
    assert!(photo(true).traps > 0);
}

#[test]
fn bands_and_threads_do_not_change_the_result() {
    // Slanted stripes and discs over areas with different settings, high enough to give each thread rows.
    let page = Page::new(48, 300, |x, y| {
        let (dx, dy) = (x.abs_diff(24), (y % 40).abs_diff(20));
        match (dx * dx + dy * dy < 120, (3 * x + y) / 17 % 4) {
            (true, _) => [120, 80, 0, 255],
            (_, 0) => YELLOW,
            (_, 1) => CYAN,
            (_, 2) => MAGENTA,
            _ => PAPER,
        }
    });
    let mut job = page.job(TrapSettings { end: EndStyle::Overlap, ..widths(3, 5) });
    job.areas.push(TrapArea { x0: 20, y0: 90, x1: 48, y1: 210, settings: None });
    job.areas.push(TrapArea { x0: 30, y0: 130, x1: 90, y1: 400, settings: Some(TrapSettings { join: JoinStyle::Bevel, ..widths(1, 2) }) });
    let whole = page.run(job.clone(), 300, None);
    assert!(whole.0 != page.planes && whole.1[0].traps > 0 && whole.1[2].traps > 0);
    job.threads = 5;
    for rows in [300, 97, 16, 1] {
        assert!(page.run(job.clone(), rows, None) == whole, "bands of {rows} rows");
    }
}

#[test]
fn a_page_over_the_memory_limit_is_refused_before_any_work_and_the_plan_fits() {
    let page = halves(YELLOW, CYAN);
    let planes: Vec<&[u8]> = page.planes.iter().map(Vec::as_slice).collect();
    let mut job = page.job(widths(2, 4));
    job.memory = 500;
    let mut trapper = Trapper::new(job.clone()).unwrap();
    assert!(matches!(trapper.push(&planes, None), Err(TrapError::Memory { limit: 500, .. })));
    assert!(matches!(trapper.plan(5), Err(TrapError::Memory { .. })));

    let tall = Page::new(20, 900, |x, y| if (x + y / 9) % 20 < 10 { YELLOW } else { CYAN });
    let mut job = tall.job(widths(2, 4));
    job.threads = 8;
    job.memory = 120_000;
    let plan = Trapper::new(job.clone()).unwrap().plan(900).unwrap();
    assert!(plan.rows < 900 && plan.memory <= job.memory && plan.bands * plan.rows >= 900, "{plan:?}");
    let (planes, _) = tall.run(job, plan.rows, None);
    assert_eq!(planes, tall.trap(widths(2, 4)).0.planes);
}

#[test]
fn impossible_jobs_are_errors() {
    let page = halves(YELLOW, CYAN);
    let job = page.job(widths(2, 2));
    let refused = |change: &dyn Fn(&mut TrapJob)| {
        let mut job = job.clone();
        change(&mut job);
        Trapper::new(job).err()
    };
    assert_eq!(refused(&|j| j.height = 0), Some(TrapError::EmptyPage));
    assert_eq!(refused(&|j| j.inks = vec![j.inks[0]; 37]), Some(TrapError::Inks(37)));
    assert_eq!(refused(&|j| j.inks[1].density = f32::NAN), Some(TrapError::Density(1)));
    assert_eq!(refused(&|j| j.areas[0].settings.as_mut().unwrap().sliding = f32::NAN), Some(TrapError::Setting("sliding")));
    assert_eq!(refused(&|j| j.areas[0].settings.as_mut().unwrap().width = u32::MAX), Some(TrapError::Width(u32::MAX)));

    let planes: Vec<&[u8]> = page.planes.iter().map(Vec::as_slice).collect();
    let mut trapper = Trapper::new(job.clone()).unwrap();
    assert_eq!(trapper.push(&planes[..3], None), Err(TrapError::Rows));
    assert_eq!(trapper.push(&[&planes[0][..30]; 4], None), Err(TrapError::Rows));
    assert_eq!(trapper.push(&planes, Some(&[0; 20])), Err(TrapError::Rows));
    trapper.push(&planes, None).unwrap();
    assert_eq!(trapper.push(&planes, None), Err(TrapError::TooManyRows));
    assert_eq!(Trapper::new(job).unwrap().finish(), Err(TrapError::MissingRows(5)));
}

#[test]
fn a_width_under_a_pixel_names_the_resolution_it_needs() {
    let at = |points, dpi| trap_width(points, dpi).unwrap();
    let small = at(0.25, 150.0);
    assert_eq!((small.pixels, small.needs_dpi), (0, Some(288)));
    assert_eq!(at(0.25, 288.0).pixels, 1);
    assert_eq!(at(f64::from(0.24_f32), 300.0).pixels, 1, "a width kept as f32");
    assert_eq!((at(0.0, 150.0).pixels, at(0.0, 150.0).needs_dpi), (0, None));
    let wide = at(6.0, 600.0);
    assert!(wide.limited && wide.pixels == at(4.0, 600.0).pixels);
    assert_eq!(trap_width(f64::NAN, 600.0), None);
    assert_eq!(trap_width(1.0, 0.0), None);
}
