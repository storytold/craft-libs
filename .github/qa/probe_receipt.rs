//! Exercise tracked printing through the application's normal helper on a private Windows queue.
use std::{fs, path::PathBuf, sync::{Arc, Mutex}, time::Duration};

fn main() {
    if let Some(code) = craft_print::spool::isolated::helper_main() {
        std::process::exit(code);
    }
    let mut args = std::env::args_os().skip(1);
    let queue = args.next().expect("queue").into_string().unwrap();
    let pdf = fs::read(PathBuf::from(args.next().expect("input"))).unwrap();
    let result_file = PathBuf::from(args.next().expect("result file"));
    let panic_once = args.next().as_deref() == Some(std::ffi::OsStr::new("panic"));
    let job = craft_print::Job { printer: Some(queue), title: "Native tracked print".into(), ..Default::default() };
    let jobs = Arc::new(craft_host::ManualJobs::new());
    let spool = craft_print::spool::Spool::new(jobs.clone());
    let events = Arc::new(Mutex::new(Vec::new()));
    let changes = events.clone();
    let first = spool.submit_tracked(pdf.clone(), job.clone(), |_, _| panic!("the cancelled job must not reach the driver"));
    let second = spool.submit_tracked(pdf, job, move |sent, total| {
        changes.lock().unwrap().push((sent,total));
        if panic_once { panic!("deliberate test of a broken progress display"); }
    });
    assert!(first.cancel());
    jobs.run_all();
    let refused = first.outcome.recv_timeout(Duration::from_secs(2)).unwrap().unwrap_err();
    assert!(matches!(refused, craft_print::submission::Failure::NotSubmitted { .. }));
    let receipt = second.outcome.recv_timeout(Duration::from_secs(2)).unwrap().unwrap();
    assert!(!second.cancel());
    let events = events.lock().unwrap();
    let expected = if panic_once { vec![(0,4)] } else { (0..=4).map(|p| (p,4)).collect() };
    assert_eq!(*events, expected);
    fs::write(result_file, serde_json::to_vec_pretty(&serde_json::json!({"receipt":receipt,"sheets":*events,"first_job":refused})).unwrap()).unwrap();
    spool.shutdown();
}
