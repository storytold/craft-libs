//! Opt-in desktop print acceptance cases. See `crates/print/docs/acceptance.md`.

#[path = "print_acceptance/fixture.rs"]
mod fixture;

use std::error::Error;
use std::io::Write as _;

use craft_print::{Backend, Cancel, Duplex, Job, Scaling};

const USAGE: &str = "print_acceptance list | fixture CASE OUTPUT.pdf | submit CASE QUEUE [--driver-settings | --media NAME]\n\
Cases: baseline, first-three, third, last-two, range, long-edge, short-edge, gray, collated,\n\
        uncollated, large, plotter, fit, cancel, error";

fn main() -> Result<(), Box<dyn Error>> {
    log::set_logger(&PrintLog)?;
    log::set_max_level(log::LevelFilter::Info);
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [] => println!("{USAGE}"),
        [list] if list == "list" => {
            for queue in craft_print::printer_queues() {
                println!("{}", queue.name);
            }
        }
        #[cfg(unix)]
        [probe, queue] if probe == "probe-cups-catalog" => {
            use craft_print::cups::{Destination, Server, media_catalog, media_catalog_at};

            let server = Server::parse(&std::env::var("CUPS_SERVER")?)?;
            println!("production={:?}", media_catalog(queue));
            println!("direct={:?}", media_catalog_at(&[server], &Destination { name: queue.clone(), is_class: false }));
        }
        [fixture, case, path] if fixture == "fixture" => {
            let case = Case::parse(case)?;
            let mut out = std::fs::OpenOptions::new().write(true).create_new(true).open(path)?;
            out.write_all(&case.pdf())?;
            println!("{path}: {:?}", case.pages);
        }
        [submit, case, queue] if submit == "submit" => run(Case::parse(case)?, queue, false, None)?,
        [submit, case, queue, settings] if submit == "submit" && settings == "--driver-settings" => {
            run(Case::parse(case)?, queue, true, None)?;
        }
        [submit, case, queue, flag, media] if submit == "submit" && flag == "--media" => run(Case::parse(case)?, queue, false, Some(media))?,
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

struct PrintLog;

impl log::Log for PrintLog {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.target().starts_with("craft_print")
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            eprintln!("{} {}: {}", record.level(), record.target(), record.args());
        }
    }

    fn flush(&self) {}
}

enum Outcome {
    Print,
    Cancel,
    MissingQueue,
}

struct Case {
    name: String,
    pages: Vec<u8>,
    plotter: bool,
    job: Job,
    outcome: Outcome,
}

impl Case {
    fn parse(name: &str) -> Result<Self, Box<dyn Error>> {
        let mut case = Self {
            name: name.into(),
            pages: vec![1, 2, 3, 4],
            plotter: false,
            job: Job { duplex: Some(Duplex::Off), ..Job::default() },
            outcome: Outcome::Print,
        };
        match name {
            "baseline" => case.job.duplex = None,
            "first-three" => case.pages = vec![1, 2, 3],
            "third" => case.pages = vec![3],
            "last-two" => case.pages = vec![3, 4],
            "range" => case.pages = vec![2, 4],
            "long-edge" => case.job.duplex = Some(Duplex::LongEdge),
            "short-edge" => case.job.duplex = Some(Duplex::ShortEdge),
            "gray" => case.job.grayscale = true,
            "collated" => case.job.copies = 2,
            "uncollated" => {
                case.job.copies = 2;
                case.job.collate = false;
            }
            "large" => case.pages = (1..=104).collect(),
            "plotter" => {
                case.pages = vec![1];
                case.plotter = true;
            }
            "fit" => {
                case.pages = vec![1];
                case.plotter = true;
                case.job.scaling = Scaling::ShrinkToFit;
            }
            "cancel" => case.outcome = Outcome::Cancel,
            "error" => case.outcome = Outcome::MissingQueue,
            _ => return Err(format!("unknown case {name:?}\n{USAGE}").into()),
        }
        Ok(case)
    }

    fn pdf(&self) -> Vec<u8> {
        fixture::pdf(&self.pages, self.plotter)
    }
}

fn run(mut case: Case, queue: &str, settings: bool, media: Option<&str>) -> Result<(), Box<dyn Error>> {
    if let Some(media) = media {
        if craft_print::backend() != Some(Backend::Cups) {
            return Err("--media is available on CUPS".into());
        }
        if media.is_empty() || media.len() > 64 || !media.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.')) {
            return Err("give a CUPS media keyword, for example Letter or iso_a4_210x297mm".into());
        }
        case.job.options.push(("media".into(), media.into()));
    }
    let installed = craft_print::printer_queues().iter().any(|printer| printer.name == queue);
    let expect_missing = matches!(case.outcome, Outcome::MissingQueue);
    if queue.is_empty() || installed == expect_missing {
        let queue_kind = if expect_missing { "nonexistent" } else { "installed" };
        return Err(format!("choose an explicit {queue_kind} queue (see list)").into());
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
    let title = format!("craft-print-{}-{}-{}", case.name, now.as_secs(), std::process::id());
    case.job.printer = Some(queue.into());
    case.job.title = title.clone();
    if settings && !craft_print::driver_settings_dialog(&mut case.job, None)? {
        return Err("driver settings cancelled or unchanged; no submission attempted".into());
    }
    println!("title={title:?} queue={queue:?} xps_driver={:?}", craft_print::xps_driver(queue));
    println!(
        "case={} pages={:?} copies={} collate={} duplex={:?} grayscale={} scaling={:?} settings={settings} media={media:?}",
        case.name, case.pages, case.job.copies, case.job.collate, case.job.duplex, case.job.grayscale, case.job.scaling
    );
    let cancel = Cancel::new();
    if matches!(case.outcome, Outcome::Cancel) && !cancel.cancel() {
        return Err("pre-submission cancel was refused".into());
    }
    let result = craft_print::submit_cancellable(&case.pdf(), &case.job, &mut |done, total| println!("progress={done}/{total}"), &cancel);
    match (case.outcome, result) {
        (Outcome::Print, Ok(ack)) => println!("spooler={ack:?}; verify the actual output"),
        (Outcome::Cancel, Err(error)) if error.to_string().to_lowercase().contains("cancel") => {
            println!("cancelled={error}; check the queue for the job title");
        }
        (Outcome::MissingQueue, Err(error)) => println!("rejected={error}; check the application and its log separately"),
        (_, Err(error)) => return Err(error.into()),
        (_, Ok(ack)) => return Err(format!("unexpected submission: {ack}").into()),
    }
    Ok(())
}
