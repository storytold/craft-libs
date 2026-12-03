//! Run the real shared helper on a disposable Windows file queue.
use std::{fs, path::PathBuf, sync::Arc, time::Duration};

fn main() {
    if let Some(code) = craft_print::spool::isolated::helper_main() {
        std::process::exit(code);
    }
    let mut args = std::env::args_os().skip(1);
    let queue = args.next().expect("queue").into_string().unwrap();
    let pdf = fs::read(PathBuf::from(args.next().expect("input"))).unwrap();
    let receipt_path = PathBuf::from(args.next().expect("result path"));
    let job = craft_print::Job { printer: Some(queue), title: "Native receipt fixture".into(), ..Default::default() };
    let spool = craft_print::spool::Spool::new(Arc::new(craft_host::ThreadJobs));
    let outcome = spool.submit_with_receipt(pdf, job).recv_timeout(Duration::from_secs(155)).unwrap();
    fs::write(receipt_path, serde_json::to_vec_pretty(&outcome).unwrap()).unwrap();
    spool.shutdown();
}
