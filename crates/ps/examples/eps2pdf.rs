//! `cargo run -p craft-ps --features read --example eps2pdf -- in.eps out.pdf`: convert one EPS.

/// At most `limit` of the warnings, free of control characters, and how many are left out. The last warning is always
/// among them: it is the error, when one ended the conversion early.
fn warning_lines(warnings: &[String], limit: usize) -> Vec<String> {
    let clean = |w: &String| {
        let mut clean = String::with_capacity(w.len());
        for ch in w.chars() {
            if ch.is_control() {
                clean.extend(ch.escape_default());
            } else {
                clean.push(ch);
            }
        }
        clean
    };
    let Some((last, first)) = warnings.split_last() else { return Vec::new() };
    let shown = first.len().min(limit.saturating_sub(1));
    let mut lines: Vec<String> = first.iter().take(shown).map(clean).collect();
    if shown < first.len() {
        lines.push(format!("({} more warnings)", first.len() - shown));
    }
    lines.push(clean(last));
    lines
}

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(input), Some(output)) = (args.first(), args.get(1)) else {
        eprintln!("usage: eps2pdf in.eps out.pdf");
        return std::process::ExitCode::FAILURE;
    };
    let bytes = match std::fs::read(input) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("{input}: {e}");
            return std::process::ExitCode::FAILURE;
        }
    };
    let t = std::time::Instant::now();
    match craft_ps::read::eps_to_pdf(&bytes, craft_ps::read::Limits::default()) {
        Ok(c) => {
            eprintln!(
                "{input}: {:.0} ms, bbox {:?}, {} warnings, {} steps, {} KiB",
                t.elapsed().as_secs_f64() * 1000.0,
                c.bbox,
                c.warnings.len(),
                c.steps,
                c.memory / 1024
            );
            for line in warning_lines(&c.warnings, 20) {
                eprintln!("  {line}");
            }
            if let Err(e) = std::fs::write(output, &c.pdf) {
                eprintln!("{output}: {e}");
                return std::process::ExitCode::FAILURE;
            }
            std::process::ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{input}: {e} ({:.0} ms)", t.elapsed().as_secs_f64() * 1000.0);
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_error_that_ended_a_conversion_is_shown_after_more_font_warnings_than_fit() {
        let eps = b"%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 100 100\n0 0 9 9 rectfill 10 20 moveto \
            [/One /Two /Three /Four] { findfont 10 scalefont setfont (A) show } forall nosuchoperator\n";
        let warnings = craft_ps::read::eps_to_pdf(eps, craft_ps::read::Limits::default()).unwrap().warnings;
        let lines = super::warning_lines(&warnings, 2);
        assert!(lines.len() < warnings.len(), "{lines:?}");
        assert!(lines.last().is_some_and(|l| l.contains("undefined")), "{lines:?} of {warnings:?}");
    }
}
