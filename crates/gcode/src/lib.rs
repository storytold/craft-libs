//! A Grbl-style G-code writer for cutting lasers and plotters.
//!
//! Modality: `G21` millimetres, `G90` absolute, feed in mm/min. Each contour is one cut: rapid
//! (`G0`) to the start with the beam off, power on, `G1` along the path, power off. Laser
//! machines take `M4` (dynamic power) plus an `S` power value in the conventional 0–1000 range,
//! or `M3` for controllers that only model a spindle ([`LaserMode`]). A contour can be traced in
//! several passes, with an optional power ramp. Coordinates are absolute millimetres, exactly as
//! given.
//!
//! [`Writer::new`] writes a file to keep: commented, fixed four-decimal coordinates.
//! [`Writer::bare`] writes the same moves for a sender that streams a job line by line and waits
//! for each `ok`: no comments, shortest coordinates. [`grbl`] has what such a sender needs from
//! the controller's side: the real-time command bytes and the reply parsers.
//!
//! Flattening curves, choosing what to cut and at what power, and machine or material presets
//! are the caller's business. Depends on no other Craft crate.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod grbl;

use std::fmt::Write as _;

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum Error {
    /// A setting, a power or a move list no machine should be sent (a feed too large to write,
    /// a scan line that does not start with a rapid). Names what is wrong and the value.
    #[error("{0}")]
    Settings(String),
    #[error("a vertex is not finite")]
    NotFinite,
}

/// Most repeated passes a job may ask for: past this the settings are a mistake, not a thick
/// material.
pub const MAX_PASSES: u32 = 10;

/// Highest power Grbl's `S` word conventionally accepts.
pub const MAX_POWER: u32 = 1000;

/// How the controller is told to fire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LaserMode {
    /// `M4`: power tracks motion (Grbl laser mode). Rapids go dark on their own, but the writer
    /// still switches off explicitly so the output is safe on any sender.
    #[default]
    Dynamic,
    /// `M3`: constant power while moving, for controllers that only understand a spindle on/off.
    Constant,
}

impl LaserMode {
    /// The G-code word that turns the tool on.
    pub fn on_command(self) -> &'static str {
        match self {
            Self::Dynamic => "M4",
            Self::Constant => "M3",
        }
    }

    /// Parse the CLI/protocol spelling.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "dynamic" | "m4" => Some(Self::Dynamic),
            "constant" | "m3" => Some(Self::Constant),
            _ => None,
        }
    }
}

/// How every contour of a program is traced. Power is given per contour.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// Feed rate while cutting, millimetres per minute.
    pub feed_mm_per_min: f64,
    /// How many times each contour is traced, 1–[`MAX_PASSES`].
    pub passes: u32,
    /// Spread the power across passes so the last one runs at full power. Useful on material
    /// that scorches at full power in one hit.
    pub ramp_power: bool,
    /// Which on/off command the controller understands.
    pub mode: LaserMode,
}

impl Default for Settings {
    fn default() -> Self {
        Self { feed_mm_per_min: 1000.0, passes: 1, ramp_power: false, mode: LaserMode::Dynamic }
    }
}

impl Settings {
    /// Checks every knob is inside its range.
    pub fn validate(&self) -> Result<(), Error> {
        check_feed(self.feed_mm_per_min)?;
        if self.passes == 0 || self.passes > MAX_PASSES {
            return Err(Error::Settings(format!("passes {} is outside the 1–{MAX_PASSES} range", self.passes)));
        }
        Ok(())
    }

    /// Power for one pass of a contour running at `base` power. Without a ramp every pass is at
    /// `base`; with one, pass `n` of `N` gets `base × n / N`, so the last pass is the full-power
    /// pass.
    pub fn power_for_pass(&self, base: u32, pass: u32) -> u32 {
        if !self.ramp_power || self.passes <= 1 || pass >= self.passes {
            return base;
        }
        let scaled = u64::from(base) * u64::from(pass) / u64::from(self.passes);
        let scaled = u32::try_from(scaled).unwrap_or(base);
        // A pass at S0 would trace the path with the beam off.
        scaled.max(1).min(base)
    }
}

fn check_feed(feed_mm_per_min: f64) -> Result<(), Error> {
    // Written to three decimals: a smaller rate would come out as `F0`, which Grbl rejects.
    // It is also scaled by 1000 to round to those decimals, so a rate whose product overflows
    // would be written as `Finf`.
    if !feed_mm_per_min.is_finite() || feed_mm_per_min < 0.001 {
        return Err(Error::Settings(format!("feed rate {feed_mm_per_min} mm/min is not a finite rate of at least 0.001")));
    }
    if !(feed_mm_per_min * 1000.0).is_finite() {
        return Err(Error::Settings(format!("feed rate {feed_mm_per_min} mm/min is too large to write to three decimals")));
    }
    Ok(())
}

/// A coordinate at up to three decimals, without trailing zeros.
fn short(v: f64) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".to_string() } else { s.to_string() }
}

/// Checks a power is one the `S` word accepts; `what` names it in the error ("power",
/// "engrave power").
pub fn check_power(what: &str, power: u32) -> Result<(), Error> {
    if power > MAX_POWER {
        return Err(Error::Settings(format!("{what} {power} is outside the 0–{MAX_POWER} range")));
    }
    Ok(())
}

/// One motion of a scan line, for [`Writer::scan_line`].
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum ScanMove {
    /// Travel with the laser off.
    Rapid { to: (f64, f64) },
    /// Move at feed speed with `power`; 0 keeps the laser off (overscan).
    Feed { to: (f64, f64), power: u32 },
}

/// Builds one program: [`Writer::new`] writes the header, [`Writer::finish`] the footer.
/// Feed and passes can change between contours ([`Writer::set_feed`], [`Writer::set_passes`]), so
/// one program can hold operations with different settings.
#[derive(Debug)]
pub struct Writer {
    out: String,
    settings: Settings,
    /// No comments, shortest coordinates: see [`Writer::bare`].
    bare: bool,
}

impl Writer {
    /// Starts a program with `banner` as its first comment line.
    pub fn new(settings: Settings, banner: &str) -> Result<Writer, Error> {
        settings.validate()?;
        let mut w = Writer { out: String::with_capacity(4096), settings, bare: false };
        w.comment(banner);
        let _ = writeln!(w.out, "G21 ; millimetres");
        let _ = writeln!(w.out, "G90 ; absolute coordinates");
        let _ = writeln!(w.out, "G17 ; XY plane");
        // Start dark: the first move is a rapid to the first contour.
        let _ = writeln!(w.out, "{} S0 ; laser off until the first cut", w.settings.mode.on_command());
        Ok(w)
    }

    /// Starts a program for a sender that streams it line by line and waits for the controller's
    /// `ok` after each: every line is a command. There are no comments ([`Writer::comment`] writes
    /// nothing), coordinates have at most three decimals and no trailing zeros, the program starts
    /// with the tool off (`M5`), and it ends with the return to the origin, each contour having
    /// switched the tool off itself.
    pub fn bare(settings: Settings) -> Result<Writer, Error> {
        settings.validate()?;
        Ok(Writer { out: "G21\nG90\nG17\nM5\n".to_string(), settings, bare: true })
    }

    /// Changes the feed rate for the contours that follow.
    pub fn set_feed(&mut self, feed_mm_per_min: f64) -> Result<(), Error> {
        check_feed(feed_mm_per_min)?;
        self.settings.feed_mm_per_min = feed_mm_per_min;
        Ok(())
    }

    /// Changes how many times each contour is traced, 1–[`MAX_PASSES`], for the contours that
    /// follow. A refused count leaves the previous one in effect.
    pub fn set_passes(&mut self, passes: u32) -> Result<(), Error> {
        if passes == 0 || passes > MAX_PASSES {
            return Err(Error::Settings(format!("passes {passes} is outside the 1–{MAX_PASSES} range")));
        }
        self.settings.passes = passes;
        Ok(())
    }

    /// A comment line. Control characters become spaces: a line break in `text` (a layer name
    /// from a file, say) would otherwise start a line the machine runs as a command. Grbl acts
    /// on its real-time bytes (`!` feed hold, `?`, `~` and everything past ASCII) wherever they
    /// arrive, comments included, so those become `_`.
    pub fn comment(&mut self, text: &str) {
        if self.bare {
            return;
        }
        let safe = |c: char| match c {
            c if c.is_control() => ' ',
            '!' | '?' | '~' => '_',
            c if !c.is_ascii() => '_',
            c => c,
        };
        let text: String = text.chars().map(safe).collect();
        let _ = writeln!(self.out, "; {text}");
    }

    /// One contour along `points` (x, y in millimetres) at `power`, traced once per pass. A
    /// closed contour ends where it started; a single point is a minimal in-and-out dot; an
    /// empty one writes nothing. A refused contour writes nothing either.
    pub fn contour(&mut self, points: &[(f64, f64)], closed: bool, power: u32) -> Result<(), Error> {
        check_power("power", power)?;
        let Some(&first) = points.first() else {
            return Ok(());
        };
        if points.iter().any(|p| !p.0.is_finite() || !p.1.is_finite()) {
            return Err(Error::NotFinite);
        }
        let mut path = points.to_vec();
        if points.len() < 2 {
            path.extend([(first.0 + 0.001, first.1), first]);
        } else if closed {
            path.push(first);
        }
        let on = self.settings.mode.on_command();
        let passes = self.settings.passes;
        let bare = self.bare;
        let xy = |p: (f64, f64)| if bare { format!("X{} Y{}", short(p.0), short(p.1)) } else { format!("X{:.4} Y{:.4}", p.0, p.1) };
        for pass in 1..=passes {
            let _ = writeln!(self.out, "G0 {}", xy(first));
            let power = self.settings.power_for_pass(power, pass);
            if passes > 1 && !bare {
                let _ = writeln!(self.out, "{on} S{power} ; pass {pass} of {passes}");
            } else {
                let _ = writeln!(self.out, "{on} S{power}");
            }
            for p in path.iter().skip(1) {
                let _ = writeln!(self.out, "G1 {} F{}", xy(*p), (self.settings.feed_mm_per_min * 1000.0).round() / 1000.0);
            }
            // Never rapid with the beam on, whatever the mode or controller.
            let _ = writeln!(self.out, "M5");
        }
        Ok(())
    }

    /// One scan line: a rapid start followed by feed moves, repeated once per pass.
    ///
    /// A feed move with power 0 keeps the head at speed with the laser off, which is how
    /// overscan runs up to and past a stroke. Each feed line carries its own `S` word, so a
    /// line is self-contained. Every rapid happens with the laser off. The whole slice is
    /// validated before a byte is written, so a refused line leaves the program unchanged.
    pub fn scan_line(&mut self, moves: &[ScanMove]) -> Result<(), Error> {
        if moves.is_empty() {
            return Ok(());
        }
        if !matches!(moves.first(), Some(ScanMove::Rapid { .. })) {
            return Err(Error::Settings("a scan line must start with a rapid".to_string()));
        }
        for m in moves {
            let to = match *m {
                ScanMove::Rapid { to } | ScanMove::Feed { to, .. } => to,
            };
            if !to.0.is_finite() || !to.1.is_finite() {
                return Err(Error::NotFinite);
            }
            if let ScanMove::Feed { power, .. } = *m {
                check_power("power", power)?;
            }
        }
        let on = self.settings.mode.on_command();
        let passes = self.settings.passes;
        let bare = self.bare;
        let feed = (self.settings.feed_mm_per_min * 1000.0).round() / 1000.0;
        let xy = |p: (f64, f64)| {
            if bare { format!("X{} Y{}", short(p.0), short(p.1)) } else { format!("X{:.4} Y{:.4}", p.0, p.1) }
        };
        for pass in 1..=passes {
            let mut beam_on = false;
            for m in moves {
                match *m {
                    ScanMove::Rapid { to } => {
                        if beam_on {
                            let _ = writeln!(self.out, "M5");
                            beam_on = false;
                        }
                        let _ = writeln!(self.out, "G0 {}", xy(to));
                    }
                    ScanMove::Feed { to, power } => {
                        if !beam_on {
                            // `S0` clears the power an earlier line left modal: Grbl keeps `S`
                            // across `M5` and would apply it the moment `M3` enables the output.
                            let _ = writeln!(self.out, "{on} S0");
                            beam_on = true;
                        }
                        let power = if power > 0 { self.settings.power_for_pass(power, pass) } else { 0 };
                        let _ = writeln!(self.out, "G1 {} S{power} F{feed}", xy(to));
                    }
                }
            }
            let _ = writeln!(self.out, "M5");
        }
        Ok(())
    }

    /// Turns the tool off, returns to the origin and gives the program.
    pub fn finish(mut self) -> String {
        if self.bare {
            self.out.push_str("G0 X0 Y0\n");
            return self.out;
        }
        let _ = writeln!(self.out, "M5 ; tool off");
        let _ = writeln!(self.out, "G0 X0 Y0 ; return to origin");
        self.out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program(settings: Settings, points: &[(f64, f64)], closed: bool) -> String {
        let mut w = Writer::new(settings, "test").unwrap();
        w.contour(points, closed, 500).unwrap();
        w.finish()
    }

    #[test]
    fn rapids_never_run_with_the_beam_on() {
        let settings = Settings { passes: 3, mode: LaserMode::Constant, ..Settings::default() };
        let mut w = Writer::new(settings, "test").unwrap();
        w.contour(&[(0.0, 0.0), (10.0, 0.0)], false, 500).unwrap();
        w.contour(&[(20.0, 0.0), (30.0, 0.0), (30.0, 5.0)], true, 200).unwrap();
        let g = w.finish();
        let mut lit = false;
        for line in g.lines().filter(|l| !l.starts_with(';')) {
            if line.starts_with("M3 S0") || line.starts_with("M5") {
                lit = false;
            } else if line.starts_with("M3 ") {
                lit = true;
            } else if line.starts_with("G0") {
                assert!(!lit, "rapid with the beam on:\n{g}");
            }
        }
        assert!(!g.contains("M4"), "{g}");
        assert_eq!(g.matches("G1 X10.0000 Y0.0000 F1000").count(), 3, "{g}");
        assert_eq!(g.matches("M3 S500 ; pass ").count(), 3, "{g}");
    }

    #[test]
    fn ramp_power_climbs_to_the_set_power() {
        let ramp = Settings { passes: 4, ramp_power: true, ..Settings::default() };
        assert_eq!([1, 2, 3, 4].map(|pass| ramp.power_for_pass(800, pass)), [200, 400, 600, 800]);
        let flat = Settings { passes: 4, ..Settings::default() };
        assert_eq!(flat.power_for_pass(800, 1), 800);
        // A ramped pass never drops to S0, which would trace with the beam off.
        let fine = Settings { passes: 10, ramp_power: true, ..Settings::default() };
        assert_eq!(fine.power_for_pass(3, 1), 1);
        let g = program(ramp, &[(0.0, 0.0), (1.0, 0.0)], false);
        assert!(g.contains("M4 S125 ; pass 1 of 4") && g.contains("M4 S500 ; pass 4 of 4"), "{g}");
    }

    #[test]
    fn grbl_real_time_bytes_never_reach_the_program() {
        let mut w = Writer::new(Settings::default(), "stop! now? ~ café").unwrap();
        w.comment("\u{18}reset\nM3 S1000\r\nG1 X9");
        let g = w.finish();
        assert!(g.starts_with("; stop_ now_ _ caf_\n"), "{g}");
        assert!(g.is_ascii() && !g.contains(['!', '?', '~', '\u{18}']), "{g}");
        // A line break in a comment would start a line the machine runs as a command.
        assert!(g.lines().all(|l| !l.starts_with("M3")), "{g}");
    }

    #[test]
    fn a_fractional_feed_is_written_not_rounded_to_zero() {
        let slow = Settings { feed_mm_per_min: 0.25, ..Settings::default() };
        assert!(program(slow, &[(0.0, 0.0), (1.0, 0.0)], false).contains(" F0.25\n"));
        assert!(program(Settings::default(), &[(0.0, 0.0), (1.0, 0.0)], false).contains(" F1000\n"));
        assert!(matches!(Writer::new(Settings { feed_mm_per_min: 0.0004, ..Settings::default() }, ""), Err(Error::Settings(_))));
    }

    #[test]
    fn a_bare_program_is_commands_only() {
        let mut w = Writer::bare(Settings { feed_mm_per_min: 1200.0, ..Settings::default() }).unwrap();
        w.comment("never written");
        w.contour(&[(0.0, 5.0), (10.0, 5.0), (10.0, 0.0)], false, 800).unwrap();
        w.set_feed(0.25).unwrap();
        w.contour(&[(-0.0001, 1.0 / 3.0), (2.5, 1e-9)], false, 0).unwrap();
        assert_eq!(
            w.finish(),
            "G21\nG90\nG17\nM5\nG0 X0 Y5\nM4 S800\nG1 X10 Y5 F1200\nG1 X10 Y0 F1200\nM5\n\
             G0 X0 Y0.333\nM4 S0\nG1 X2.5 Y0 F0.25\nM5\nG0 X0 Y0\n"
        );
        // Passes repeat the contour without a comment; the mode still picks the on command.
        let mut w = Writer::bare(Settings { passes: 2, mode: LaserMode::Constant, ..Settings::default() }).unwrap();
        w.contour(&[(0.0, 0.0), (1.0, 0.0)], false, 5).unwrap();
        assert_eq!(w.finish(), "G21\nG90\nG17\nM5\nG0 X0 Y0\nM3 S5\nG1 X1 Y0 F1000\nM5\nG0 X0 Y0\nM3 S5\nG1 X1 Y0 F1000\nM5\nG0 X0 Y0\n");
        assert!(matches!(Writer::bare(Settings { passes: 0, ..Settings::default() }), Err(Error::Settings(_))));
    }

    #[test]
    fn a_feed_too_large_to_write_says_so() {
        let mut w = Writer::new(Settings::default(), "").unwrap();
        let Err(Error::Settings(msg)) = w.set_feed(f64::MAX) else { panic!("f64::MAX must be refused") };
        assert!(msg.contains("too large"), "{msg}");
        let Err(Error::Settings(msg)) = w.set_feed(f64::NAN) else { panic!("NaN must be refused") };
        assert!(!msg.contains("too large"), "{msg}");
    }

    #[test]
    fn set_feed_refuses_a_bad_rate_and_keeps_the_old_one() {
        let mut w = Writer::new(Settings::default(), "").unwrap();
        for feed in [0.0, -1.0, f64::NAN, f64::INFINITY, 0.0004, f64::MAX] {
            assert!(matches!(w.set_feed(feed), Err(Error::Settings(_))));
        }
        w.contour(&[(0.0, 0.0), (1.0, 0.0)], false, 1).unwrap();
        w.set_feed(300.0).unwrap();
        w.contour(&[(0.0, 0.0), (2.0, 0.0)], false, 1).unwrap();
        let g = w.finish();
        assert!(g.contains("G1 X1.0000 Y0.0000 F1000\n") && g.contains("G1 X2.0000 Y0.0000 F300\n"), "{g}");
    }

    #[test]
    fn a_program_that_never_changes_passes_keeps_its_bytes() {
        let mut w = Writer::new(Settings { passes: 2, ..Settings::default() }, "golden").unwrap();
        w.contour(&[(0.0, 0.0), (10.0, 0.0), (10.0, 5.0)], true, 500).unwrap();
        assert_eq!(
            w.finish(),
            "; golden\nG21 ; millimetres\nG90 ; absolute coordinates\nG17 ; XY plane\n\
             M4 S0 ; laser off until the first cut\n\
             G0 X0.0000 Y0.0000\nM4 S500 ; pass 1 of 2\n\
             G1 X10.0000 Y0.0000 F1000\nG1 X10.0000 Y5.0000 F1000\nG1 X0.0000 Y0.0000 F1000\nM5\n\
             G0 X0.0000 Y0.0000\nM4 S500 ; pass 2 of 2\n\
             G1 X10.0000 Y0.0000 F1000\nG1 X10.0000 Y5.0000 F1000\nG1 X0.0000 Y0.0000 F1000\nM5\n\
             M5 ; tool off\nG0 X0 Y0 ; return to origin\n"
        );
    }

    #[test]
    fn set_passes_traces_like_a_writer_built_with_that_count() {
        let path = [(0.0, 0.0), (4.0, 0.0), (4.0, 2.0)];
        let mut w = Writer::new(Settings::default(), "test").unwrap();
        w.set_passes(3).unwrap();
        w.contour(&path, true, 500).unwrap();
        assert_eq!(w.finish(), program(Settings { passes: 3, ..Settings::default() }, &path, true));
    }

    #[test]
    fn set_passes_refuses_a_bad_count_and_keeps_the_old_one() {
        let mut w = Writer::new(Settings { passes: 2, ..Settings::default() }, "").unwrap();
        for passes in [0, MAX_PASSES + 1, u32::MAX] {
            assert!(matches!(w.set_passes(passes), Err(Error::Settings(_))));
        }
        w.contour(&[(0.0, 0.0), (1.0, 0.0)], false, 1).unwrap();
        assert_eq!(w.finish().matches("G1 ").count(), 2);
    }

    #[test]
    fn operations_with_different_pass_counts_share_one_program() {
        let mut w = Writer::new(Settings::default(), "").unwrap();
        w.set_passes(1).unwrap();
        w.contour(&[(0.0, 0.0), (1.0, 0.0)], false, 100).unwrap();
        w.set_passes(2).unwrap();
        w.contour(&[(5.0, 0.0), (6.0, 0.0)], false, 100).unwrap();
        let g = w.finish();
        assert_eq!(g.matches("G1 X1.0000").count(), 1, "{g}");
        assert_eq!(g.matches("G1 X6.0000").count(), 2, "{g}");
        assert_eq!(g.matches("; pass ").count(), 2, "{g}");
        assert!(g.contains("S100 ; pass 1 of 2") && g.contains("S100 ; pass 2 of 2"), "{g}");
        assert!(g.find("; pass 1 of 2").unwrap() > g.find("G1 X1.0000").unwrap(), "{g}");
    }

    fn scan(settings: Settings, moves: &[ScanMove]) -> String {
        let mut w = Writer::new(settings, "test").unwrap();
        w.scan_line(moves).unwrap();
        w.finish()
    }

    #[test]
    fn rapids_never_carry_the_beam() {
        let moves = [
            ScanMove::Rapid { to: (0.0, 0.0) },
            ScanMove::Feed { to: (10.0, 0.0), power: 500 },
            ScanMove::Rapid { to: (20.0, 0.0) },
            ScanMove::Feed { to: (30.0, 0.0), power: 500 },
            ScanMove::Rapid { to: (40.0, 0.0) },
        ];
        for mode in [LaserMode::Dynamic, LaserMode::Constant] {
            let g = scan(Settings { mode, ..Settings::default() }, &moves);
            let mut lit = false;
            for line in g.lines().filter(|l| !l.starts_with(';')) {
                if line.starts_with("M5") {
                    lit = false;
                } else if line == "M4 S0" || line == "M3 S0" {
                    lit = true;
                } else if line.starts_with("G0") {
                    assert!(!lit, "rapid with the beam on:\n{g}");
                    assert!(!line.contains('S'), "rapid carries power:\n{g}");
                }
            }
        }
    }

    #[test]
    fn feed_moves_carry_power_and_feed() {
        let g = scan(
            Settings::default(),
            &[
                ScanMove::Rapid { to: (0.0, 0.0) },
                ScanMove::Feed { to: (1.0, 0.0), power: 500 },
                ScanMove::Feed { to: (2.0, 0.0), power: 500 },
                ScanMove::Feed { to: (3.0, 0.0), power: 0 },
            ],
        );
        assert!(g.contains("G1 X1.0000 Y0.0000 S500 F1000\n"), "{g}");
        assert!(g.contains("G1 X2.0000 Y0.0000 S500 F1000\n"), "{g}");
        assert!(g.contains("G1 X3.0000 Y0.0000 S0 F1000\n"), "{g}");
    }

    #[test]
    fn beam_on_word_follows_a_mid_line_rapid() {
        let moves = [
            ScanMove::Rapid { to: (0.0, 0.0) },
            ScanMove::Feed { to: (1.0, 0.0), power: 500 },
            ScanMove::Rapid { to: (2.0, 0.0) },
            ScanMove::Feed { to: (3.0, 0.0), power: 500 },
        ];
        for mode in [LaserMode::Dynamic, LaserMode::Constant] {
            let on = format!("{} S0", mode.on_command());
            let g = scan(Settings { mode, ..Settings::default() }, &moves);
            let lines: Vec<_> = g.lines().filter(|l| !l.starts_with(';')).collect();
            let at = |prefix: &str| lines.iter().position(|l| l.starts_with(prefix)).unwrap();
            let (first_feed, second_rapid, second_feed) = (at("G1 X1"), at("G0 X2"), at("G1 X3"));
            // The beam goes off before the second rapid and comes back on only after it, dark,
            // right before the second feed: between the two, nothing else moves.
            assert_eq!(lines[second_rapid - 1], "M5", "{mode:?}\n{g}");
            assert!(first_feed < second_rapid - 1, "{mode:?}\n{g}");
            assert_eq!(lines[second_rapid + 1], on, "{mode:?}\n{g}");
            assert_eq!(second_feed, second_rapid + 2, "{mode:?}\n{g}");
            assert_eq!(lines.iter().filter(|l| **l == on).count(), 2, "{mode:?}\n{g}");
        }

        let two =
            scan(Settings { passes: 2, ..Settings::default() }, &[ScanMove::Rapid { to: (0.0, 0.0) }, ScanMove::Feed { to: (1.0, 0.0), power: 5 }]);
        assert_eq!(two.matches("\nM4 S0\n").count(), 2, "{two}");
    }

    #[test]
    fn refused_line_writes_nothing() {
        let mut w = Writer::new(Settings::default(), "test").unwrap();
        let before = w.out.clone();
        let bad = [
            vec![ScanMove::Feed { to: (0.0, 0.0), power: 1 }],
            vec![ScanMove::Rapid { to: (f64::NAN, 0.0) }],
            vec![ScanMove::Rapid { to: (0.0, 0.0) }, ScanMove::Feed { to: (1.0, 0.0), power: MAX_POWER + 1 }],
        ];
        for moves in bad {
            assert!(w.scan_line(&moves).is_err());
            assert_eq!(w.out, before);
        }
    }

    #[test]
    fn beam_is_enabled_dark_so_no_earlier_power_returns() {
        let moves = [ScanMove::Rapid { to: (0.0, 0.0) }, ScanMove::Feed { to: (1.0, 0.0), power: 800 }];
        for mode in [LaserMode::Dynamic, LaserMode::Constant] {
            let g = scan(Settings { mode, ..Settings::default() }, &moves);
            let lines: Vec<_> = g.lines().collect();
            let on = lines.iter().rposition(|l| l.starts_with(mode.on_command())).unwrap();
            let feed = lines.iter().position(|l| l.starts_with("G1 ")).unwrap();
            assert_eq!(lines[on], format!("{} S0", mode.on_command()), "{g}");
            assert!(on < feed, "{g}");
        }
    }

    #[test]
    fn passes_repeat_the_whole_line() {
        let moves = [ScanMove::Rapid { to: (0.0, 0.0) }, ScanMove::Feed { to: (1.0, 0.0), power: 800 }];
        let g = scan(Settings { passes: 2, ..Settings::default() }, &moves);
        assert_eq!(g.matches("G1 ").count(), 2, "{g}");

        let ramp = scan(Settings { passes: 4, ramp_power: true, ..Settings::default() }, &moves);
        for s in [200, 400, 600, 800] {
            assert!(ramp.contains(&format!(" S{s} F1000")), "{ramp}");
        }

        let off = scan(
            Settings { passes: 2, ramp_power: true, ..Settings::default() },
            &[ScanMove::Rapid { to: (0.0, 0.0) }, ScanMove::Feed { to: (1.0, 0.0), power: 0 }],
        );
        assert_eq!(off.matches(" S0 F1000").count(), 2, "{off}");
    }

    #[test]
    fn scan_line_honours_set_passes() {
        let moves = [ScanMove::Rapid { to: (0.0, 0.0) }, ScanMove::Feed { to: (1.0, 0.0), power: 500 }];
        let mut w = Writer::new(Settings::default(), "").unwrap();
        w.set_passes(2).unwrap();
        w.scan_line(&moves).unwrap();
        assert_eq!(w.finish().matches("G1 ").count(), 2);
    }

    #[test]
    fn empty_line_writes_nothing() {
        let mut w = Writer::new(Settings::default(), "").unwrap();
        let before = w.out.clone();
        w.scan_line(&[]).unwrap();
        assert_eq!(w.out, before);
    }
}
