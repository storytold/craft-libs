//! Starting a runner that is installed and not running. The program is this test program, which is
//! a runner when [`CHILD`] is set.

use std::path::Path;
use std::time::Duration;

use craft_runner::protocol::{Click, Prompt};
use craft_runner::testing::StandInRunner;
use craft_runner::{Availability, PROGRAM, Program, Runner};

/// Only a run that fails waits this long.
const HANG: Duration = Duration::from_secs(60);
/// The folder for the instance record of the child process.
const CHILD: &str = "CRAFT_RUNNER_TEST_FOLDER";

#[test]
fn a_job_starts_the_installed_runner() {
    if let Ok(folder) = std::env::var(CHILD) {
        let runner = StandInRunner::start_in(Path::new(&folder), PROGRAM).unwrap();
        // The test below drops the picture last, and that ends this process.
        runner.wait_for_call("picture.close", 1);
        return;
    }
    // Only its folder is used.
    let stand_in = StandInRunner::start().unwrap();
    stand_in.stop();
    let mut options = stand_in.options();
    options.start_on_demand = true;
    let folder = options.runtime.as_ref().unwrap().path().to_str().unwrap().to_string();
    options.program = Some(Program {
        path: std::env::current_exe().unwrap(),
        args: ["--exact", "start::a_job_starts_the_installed_runner"].map(Into::into).to_vec(),
        env: vec![(CHILD.into(), folder)],
    });
    let runner = Runner::new(options);
    assert_eq!(runner.look().wait(HANG), Some(Ok(Availability::NotRunning)), "looking starts nothing");
    let picture = runner.picture(1, 1, 4, vec![255; 4]).unwrap();
    let segmented = runner.segment(&picture, Prompt::Clicks(vec![Click::include(0.0, 0.0)])).wait(HANG).unwrap().unwrap();
    assert_eq!(segmented.mask.pixels(), [255]);
    assert!(matches!(runner.look().wait(HANG), Some(Ok(Availability::Ready(_)))));
    drop(picture);
}
