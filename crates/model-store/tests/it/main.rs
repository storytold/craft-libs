//! The installation of models. The host of the test gives the files.

use craft_runner::protocol::JobType;
use craft_runner::{Availability, RunnerError};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use sidecraft_guard::read_text;

use crate::host::{HANG, Home, Wire, click, pixels};

const FILE: &[u8] = b"0123456789";

/// The settings with one model, which has one file of 10 bytes.
fn settings(address: &str) -> Value {
    let sum: String = Sha256::digest(FILE).iter().map(|byte| format!("{byte:02x}")).collect();
    let file = json!({"name": "m.bin", "url": format!("{address}/m.bin"), "bytes": 10, "sha256": sum});
    json!({"models": [{"id": "m", "name": "A model", "license": "None", "files": [file]}], "needs": "m"})
}

/// The file of the model that is installed.
fn installed(home: &Home) -> Vec<u8> {
    read_text(&home.data().join("models/m/m.bin"), 100).unwrap().into_bytes()
}

fn is_installed(app: &mut Wire) -> bool {
    app.call("model.list", json!({})).unwrap()["models"][0]["installed"].as_bool().unwrap()
}

#[test]
fn a_model_is_installed_used_and_removed() {
    let home = Home::new(settings);
    let app = home.app();
    let Availability::Ready(able) = app.start().wait(HANG).unwrap().unwrap() else { panic!("not ready") };
    let segment = able.job(&JobType::Segment).unwrap();
    assert!(!segment.ready);
    assert_eq!((segment.missing[0].what.as_str(), segment.missing[0].id.as_deref()), ("model", Some("m")));
    let [model] = app.models().wait(HANG).unwrap().unwrap().try_into().unwrap();
    assert_eq!((model.installed, model.download_bytes, model.license.as_deref()), (false, Some(10), Some("None")));
    let picture = app.picture(2, 1, 8, pixels()).unwrap();
    let refused = app.segment(&picture, click(0.0)).wait(HANG).unwrap();
    assert!(matches!(refused, Err(RunnerError::NotReady { .. })), "{refused:?}");

    let install = app.install_model("m");
    home.host.next("/m.bin").answer(FILE);
    assert_eq!(install.wait(HANG), Some(Ok(())));
    assert!(app.models().wait(HANG).unwrap().unwrap()[0].installed);
    assert_eq!(installed(&home), FILE);

    let job = app.segment(&picture, click(0.0));
    home.host.next("/work").answer("mask");
    assert_eq!(job.wait(HANG).unwrap().unwrap().mask.pixels(), [255, 0]);

    assert_eq!(app.remove_model("m").wait(HANG), Some(Ok(())));
    assert!(!app.models().wait(HANG).unwrap().unwrap()[0].installed);
    assert!(!home.data().join("models/m").exists());
}

#[test]
fn a_model_whose_file_changed_is_not_used() {
    let home = Home::new(settings);
    let mut app = home.wire();
    let job = app.install("m");
    home.host.next("/m.bin").answer(FILE);
    assert_eq!(app.ended(&job)["state"], "done");

    // the same size, and one byte is another one
    std::fs::write(home.data().join("models/m/m.bin"), b"0123456780").unwrap();
    let ticket = app.picture();
    let job = app.start(&ticket).unwrap();
    let text = app.failure(&job);
    assert!(text.contains("have changed"), "{text}");
    assert!(!home.host.has_request(), "the engine must not run");
    assert!(!is_installed(&mut app));
    assert_eq!(app.start(&ticket).unwrap_err().code, "not_ready");
    assert!(home.log().contains("the files of a model changed"));

    let job = app.install("m");
    home.host.next("/m.bin").answer(FILE);
    assert_eq!(app.ended(&job)["state"], "done");
    assert_eq!(installed(&home), FILE);
    let job = app.start(&ticket).unwrap();
    home.host.next("/work").answer("mask");
    assert_eq!(app.ended(&job)["state"], "done");
}

#[test]
fn a_model_that_is_not_valid_is_left_out_and_noted() {
    let home = Home::new(|address| {
        let mut settings = settings(address);
        let mut wrong = settings["models"][0].clone();
        wrong["id"] = json!("../m");
        settings["models"].as_array_mut().unwrap().push(wrong);
        settings
    });
    let mut app = home.wire();
    assert_eq!(app.call("model.list", json!({})).unwrap()["models"].as_array().unwrap().len(), 1);
    assert!(home.log().contains("not valid and were left out: 1\n"));
}

#[test]
fn a_download_that_was_cut_off_goes_on_from_there() {
    let home = Home::new(settings);
    let mut app = home.wire();
    let job = app.install("m");
    let request = home.host.next("/m.bin");
    assert_eq!(request.range, None);
    request.send("200 OK\r\nContent-Length: 10", &FILE[..4]);
    assert!(app.failure(&job).contains("cut off"));
    assert!(!is_installed(&mut app));

    let job = app.install("m");
    let request = home.host.next("/m.bin");
    assert_eq!(request.range.as_deref(), Some("bytes=4-"));
    request.send("206 Partial Content\r\nContent-Length: 6\r\nContent-Range: bytes 4-9/10", &FILE[4..]);
    assert_eq!(app.ended(&job)["state"], "done");
    assert!(is_installed(&mut app));
}

#[test]
fn a_server_that_sends_the_whole_file_again_is_understood() {
    let home = Home::new(settings);
    let mut app = home.wire();
    let job = app.install("m");
    home.host.next("/m.bin").send("200 OK\r\nContent-Length: 10", &FILE[..4]);
    app.failure(&job);
    let job = app.install("m");
    let request = home.host.next("/m.bin");
    assert!(request.range.is_some());
    request.answer(FILE);
    assert_eq!(app.ended(&job)["state"], "done");
    assert_eq!(installed(&home), FILE);
}

#[test]
fn a_file_that_is_wrong_is_removed() {
    let home = Home::new(settings);
    let mut app = home.wire();
    for (head, body, reason) in [
        ("200 OK\r\nContent-Length: 11", &b"01234567890"[..], "expected size"),
        ("200 OK", b"01234567890", "expected size"),
        ("200 OK\r\nContent-Length: 10", b"012345678X", "SHA-256"),
    ] {
        let job = app.install("m");
        let request = home.host.next("/m.bin");
        assert_eq!(request.range, None, "nothing may be left of the last one");
        request.send(head, body);
        let text = app.failure(&job);
        assert!(text.contains(reason), "{text}");
        assert!(!is_installed(&mut app));
        assert!(!home.data().join("models/m").exists());
        assert!(!home.data().join("parts/m/m.bin").exists());
    }
    let job = app.install("m");
    home.host.next("/m.bin").send("404 Not Found\r\nContent-Length: 0", b"");
    assert!(app.failure(&job).contains("404"));
}

#[test]
fn a_download_does_not_start_when_the_disk_has_too_little_space() {
    let home = Home::new(|address| {
        let mut settings = settings(address);
        // one byte less than the download and the space that has to stay free
        settings["free_space"] = json!((1u64 << 30) + 9);
        settings
    });
    let mut app = home.wire();
    let job = app.install("m");
    assert!(app.failure(&job).contains("not enough free space"));
    assert!(!home.host.has_request());
}

#[test]
fn a_download_stops_when_the_disk_becomes_full() {
    let home = Home::new(|address| {
        let mut settings = settings(address);
        settings["free_space_later"] = json!((1u64 << 30) - 1);
        settings
    });
    let mut app = home.wire();
    let job = app.install("m");
    home.host.next("/m.bin").answer(FILE);
    let text = app.failure(&job);
    assert!(text.contains("became full"), "{text}");
    assert!(!is_installed(&mut app));
    assert!(!home.data().join("parts/m").exists());
}

#[test]
fn a_download_that_fails_before_reporting_progress_is_discarded_when_the_disk_is_full() {
    let home = Home::new(|address| {
        let mut settings = settings(address);
        settings["free_space_later"] = json!((1u64 << 30) - 1);
        settings
    });
    let mut app = home.wire();
    let job = app.install("m");
    home.host.next("/m.bin").send("200 OK\r\nContent-Length: 10", b"");
    let text = app.failure(&job);
    assert!(text.contains("became full"), "{text}");
    assert!(!home.data().join("parts/m").exists());
}

#[test]
fn a_download_that_is_canceled_leaves_nothing() {
    let home = Home::new(settings);
    let mut app = home.wire();
    let job = app.install("m");
    let request = home.host.next("/m.bin");
    app.cancel(&job);
    assert_eq!(app.state(&job), "canceled");
    assert!(request.ends_unanswered(), "the worker must end");
    // the model can be removed when the worker has ended
    app.until("model.remove", json!({"model": "m"}), Result::is_ok).unwrap();
    assert!(!home.data().join("parts/m").exists());
    assert!(!home.data().join("models/m").exists());
}

#[test]
fn an_installation_goes_on_when_its_app_ends() {
    let home = Home::new(|address| {
        let mut settings = settings(address);
        // one picture
        settings["pictures"] = json!(8);
        settings
    });
    let mut app = home.wire();
    let mut other = home.wire();
    app.install("m");
    let request = home.host.next("/m.bin");
    app.open();
    assert_eq!(other.refused_picture(), "busy");
    drop(app);
    // there is space again when the program has seen the end of the app
    other.open_when_there_is_space();
    drop(other);
    request.answer(FILE);
    // no app is there any more, so the program ends after the installation
    home.wait_for_end();
    assert!(home.data().join("models/m/model.json").exists());
    assert!(is_installed(&mut home.wire()));
}

#[test]
fn a_model_that_is_busy_stays_as_it_is() {
    let home = Home::new(settings);
    let mut app = home.wire();
    let model = json!({"model": "m"});
    assert_eq!(app.refused("model.install", json!({"model": "../m"})), "bad_params");
    let job = app.install("m");
    let request = home.host.next("/m.bin");
    assert_eq!(app.refused("model.install", model.clone()), "busy");
    assert_eq!(app.refused("model.remove", model.clone()), "busy");
    request.answer(FILE);
    assert_eq!(app.ended(&job)["state"], "done");

    let ticket = app.picture();
    let job = app.start(&ticket).unwrap();
    let request = home.host.next("/work");
    assert_eq!(app.refused("model.remove", model.clone()), "busy");
    request.answer("mask");
    assert_eq!(app.ended(&job)["state"], "done");
    app.call("model.remove", model).unwrap();
    assert_eq!(app.start(&ticket).unwrap_err().code, "not_ready");
}
