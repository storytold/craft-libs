#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Behaviour tests of `security`.

use super::*;
use craft_ui::testing::trial;

const TOKEN: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

fn names() -> (crate::args::FlagNames, crate::args::EnvNames) {
    (crate::args::FlagNames::default(), crate::args::EnvNames::for_app("PHOTOCRAFT"))
}

fn scratch_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("craft-automation-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// One frame through a fresh handshake: the reply and whether it authenticated.
fn one_frame(line: &str, token: &str) -> (Value, bool) {
    let (reply, step) = ServerHandshake::new().reply(line, token);
    (reply, step == AuthStep::Authenticated)
}

fn auth_line(token: &str) -> String {
    format!(r#"{{"id": 7, "method": "auth", "params": {{"token": "{token}"}}}}"#)
}

fn challenge_line(client_nonce: &str) -> String {
    serde_json::json!({"id": 1, "method": CHALLENGE_METHOD, "params": {"clientNonce": client_nonce}}).to_string()
}

fn proof_line(proof: &str) -> String {
    serde_json::json!({"id": 2, "method": AUTH_METHOD, "params": {"proof": proof}}).to_string()
}

// The one-frame `auth {token}` still authenticates; anything else as a first line is refused.
#[trial]
fn the_one_frame_token_auth_still_authenticates() {
    let refused = |id: Value| serde_json::json!({"id": id, "ok": false, "error": "authentication required"});

    let (reply, ok) = one_frame(&auth_line(TOKEN), TOKEN);
    assert!(ok);
    assert_eq!(reply, serde_json::json!({"id": 7, "ok": true, "result": {"authenticated": true}}));

    // The server's copy is lower-cased; a client sends the token as configured.
    assert!(one_frame(&auth_line(&TOKEN.to_uppercase()), TOKEN).1);

    let wrong = TOKEN.replace('0', "1");
    assert_eq!(one_frame(&auth_line(&wrong), TOKEN), (refused(7.into()), false));
    assert_eq!(one_frame(&auth_line("short"), TOKEN), (refused(7.into()), false));
    let other_method = format!(r#"{{"id": 8, "method": "ui.click", "params": {{"token": "{TOKEN}"}}}}"#);
    assert_eq!(one_frame(&other_method, TOKEN), (refused(8.into()), false));
    assert_eq!(one_frame("not json", TOKEN), (refused(Value::Null), false));

    let already = |id: i64| serde_json::json!({"id": id, "ok": false, "error": "already authenticated"});
    assert_eq!(repeat_auth_reply(&auth_line(TOKEN)).unwrap(), already(7));
    assert_eq!(repeat_auth_reply(&challenge_line(TOKEN)).unwrap(), already(1));
    assert_eq!(repeat_auth_reply(r#"{"id": 1, "method": "ui.click"}"#), None);
    assert_eq!(repeat_auth_reply("not json"), None);
}

// An app may serve any printable token it accepts, not only the hex form this module makes: such a
// token authenticates as given, in one frame or through the challenge, and a wrong token of its
// length, or the token in another case, does not.
#[trial]
fn a_printable_token_authenticates_only_as_given() {
    let token = "Tc-control_Token.20!";
    assert!(!is_hex256(token));
    assert!(one_frame(&auth_line(token), token).1, "the token as given authenticates");
    let (lower, upper) = (token.to_ascii_lowercase(), token.to_ascii_uppercase());
    for supplied in ["Tc-control_Token.21!", lower.as_str(), upper.as_str()] {
        assert_eq!(supplied.len(), token.len());
        assert!(!one_frame(&auth_line(supplied), token).1, "{supplied} is refused");
    }
    assert!(!token_matches("", ""), "an empty server token matches nothing");

    let client_nonce = generate_nonce().unwrap();
    let proved = |held: &str| {
        let mut server = ServerHandshake::new();
        let (reply, step) = server.reply(&challenge_line(&client_nonce), token);
        assert_eq!(step, AuthStep::Challenged, "{reply}");
        let server_nonce = reply["result"]["serverNonce"].as_str().unwrap().to_owned();
        let proof = handshake_proof(held, ProofRole::Client, &client_nonce, &server_nonce).unwrap();
        server.reply(&proof_line(&proof), token).1 == AuthStep::Authenticated
    };
    assert!(proved(token), "a proof keyed by the token authenticates");
    assert!(!proved(&lower), "a proof keyed by the token in another case does not");
}

// A client proves it holds the token, and learns that the server does, without the token crossing
// the wire.
#[trial]
fn challenge_authentication_proves_the_token_both_ways_without_sending_it() {
    let token = generate_token().unwrap();
    let client_nonce = generate_nonce().unwrap();
    let mut server = ServerHandshake::new();
    let (reply, step) = server.reply(&challenge_line(&client_nonce), &token);
    assert_eq!(step, AuthStep::Challenged, "{reply}");
    assert!(!reply.to_string().contains(&token), "the challenge reply must not carry the token");
    let server_nonce = reply["result"]["serverNonce"].as_str().unwrap();
    let server_proof = reply["result"]["serverProof"].as_str().unwrap();
    assert!(is_hex256(server_nonce) && server_nonce != client_nonce);
    assert!(proof_matches(&token, ProofRole::Server, &client_nonce, server_nonce, server_proof));
    // A server holding another token cannot produce that proof.
    let other = generate_token().unwrap();
    assert!(!proof_matches(&other, ProofRole::Server, &client_nonce, server_nonce, server_proof));
    // The server's proof is not the client's: replaying it back does not authenticate.
    assert!(!proof_matches(&token, ProofRole::Client, &client_nonce, server_nonce, server_proof));

    let proof = handshake_proof(&token, ProofRole::Client, &client_nonce, server_nonce).unwrap();
    assert_ne!(proof, token);
    let (reply, step) = server.reply(&proof_line(&proof), &token);
    assert_eq!(step, AuthStep::Authenticated, "{reply}");
    assert_eq!(reply["result"]["authenticated"], true);
}

// After a challenge, a wrong, missing or token-shaped proof, the token itself, a second challenge
// and a control method are all refused, and a malformed nonce gets no challenge.
#[trial]
fn challenge_authentication_refuses_a_wrong_or_missing_proof() {
    let token = generate_token().unwrap();
    let client_nonce = generate_nonce().unwrap();
    let wrong = handshake_proof(&generate_token().unwrap(), ProofRole::Client, &client_nonce, &client_nonce).unwrap();
    let bad_proofs = [proof_line(&wrong), proof_line(&token), serde_json::json!({"id": 2, "method": AUTH_METHOD, "params": {}}).to_string()];
    for line in bad_proofs {
        let mut server = ServerHandshake::new();
        assert_eq!(server.reply(&challenge_line(&client_nonce), &token).1, AuthStep::Challenged);
        let (reply, step) = server.reply(&line, &token);
        assert_eq!(step, AuthStep::Rejected, "{line}: {reply}");
        assert_eq!(reply["error"], "authentication required");
    }
    for line in [auth_line(&token), challenge_line(&client_nonce), r#"{"id":3,"method":"methods"}"#.to_owned()] {
        let mut server = ServerHandshake::new();
        assert_eq!(server.reply(&challenge_line(&client_nonce), &token).1, AuthStep::Challenged);
        assert_eq!(server.reply(&line, &token).1, AuthStep::Rejected, "{line}");
    }
    for nonce in ["", "short", &"g".repeat(64), &"a".repeat(65)] {
        let (reply, step) = ServerHandshake::new().reply(&challenge_line(nonce), &token);
        assert_eq!(step, AuthStep::Rejected, "{nonce}: {reply}");
        assert!(reply.get("result").is_none());
    }
}

// A missing token never causes this policy to create a file.
#[trial]
fn given_server_token_never_generates_or_writes() {
    assert_eq!(given_server_token(Some(&TOKEN.to_uppercase()), None).unwrap(), TOKEN);
    assert!(given_server_token(Some("bad"), None).is_err());
    assert!(given_server_token(None, None).is_err());
    let dir = scratch_dir("given-token");
    let file = dir.join("token");
    assert!(given_server_token(None, Some(&file)).is_err());
    assert!(!file.exists());
    let created = server_token(None, Some(&file)).unwrap();
    assert_eq!(given_server_token(None, Some(&file)).unwrap(), created);
    assert!(given_server_token(Some(TOKEN), Some(&file)).is_err());
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[trial]
fn a_new_token_file_is_not_made_through_a_broken_link_or_over_another() {
    let dir = scratch_dir("token-link");
    let (link, target) = (dir.join("link"), dir.join("target"));
    std::os::unix::fs::symlink(&target, &link).unwrap();
    assert!(server_token(None, Some(&link)).is_err());
    assert!(!target.exists());
    std::fs::write(&target, "theirs").unwrap();
    assert_eq!(create_token_file(&target, TOKEN).unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "theirs");
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(target_os = "macos")]
#[trial]
fn a_new_token_file_gets_no_access_control_list() {
    let dir = scratch_dir("token-list");
    craft_testkit::temp::share_new_entries(&dir).unwrap();
    let file = dir.join("token");
    let created = server_token(None, Some(&file)).unwrap();
    assert!(!craft_platform::owner_only::has_access_list(&file).unwrap());
    assert_eq!(server_token(None, Some(&file)).unwrap(), created);
    let _ = std::fs::remove_dir_all(dir);
}

/// A folder whose new files get an access control list, and a token file in it with one and mode 0600.
#[cfg(target_os = "macos")]
fn token_file_with_list(name: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch_dir(name);
    craft_testkit::temp::share_new_entries(&dir).unwrap();
    let file = dir.join("token");
    std::fs::write(&file, format!("{TOKEN}\n")).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert!(craft_platform::owner_only::has_access_list(&file).unwrap());
    (dir, file)
}

#[cfg(target_os = "macos")]
#[trial]
fn an_existing_token_file_loses_its_access_control_list_when_it_is_read() {
    let (dir, file) = token_file_with_list("token-list-read");
    assert_eq!(given_server_token(None, Some(&file)).unwrap(), TOKEN);
    assert!(!craft_platform::owner_only::has_access_list(&file).unwrap());
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(target_os = "macos")]
#[trial]
fn a_token_file_whose_access_control_list_cannot_be_removed_is_refused() {
    let (dir, file) = token_file_with_list("token-list-locked");
    let flag = |flag: &str| std::process::Command::new("/usr/bin/chflags").arg(flag).arg(&file).status().unwrap().success();
    assert!(flag("uchg"));
    let read = server_token(None, Some(&file));
    assert!(flag("nouchg"));
    let error = read.unwrap_err().to_string();
    assert!(error.contains("access control list can't be removed"), "{error}");
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(target_os = "macos")]
#[trial]
fn a_file_without_a_valid_token_keeps_its_access_control_list() {
    let (dir, file) = token_file_with_list("token-list-invalid");
    std::fs::write(&file, "not a token").unwrap();
    assert!(given_server_token(None, Some(&file)).is_err());
    assert!(craft_platform::owner_only::has_access_list(&file).unwrap());
    let _ = std::fs::remove_dir_all(dir);
}

// Tokens are 64 lower-case hex; a file token is trimmed; both supplied is a conflict.
#[trial]
fn server_token_sources_and_validation() {
    let generated = generate_token().unwrap();
    validate_token(&generated).unwrap();
    assert_ne!(generated, generate_token().unwrap());
    assert!(generated.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));

    let bad = validate_token(&TOKEN[1..]).unwrap_err();
    assert_eq!(bad.to_string(), "control token must contain exactly 64 hexadecimal characters");
    assert!(validate_token(&format!("{}g", &TOKEN[1..])).is_err());

    assert_eq!(server_token(Some(&TOKEN.to_uppercase()), None).unwrap(), TOKEN);
    let dir = scratch_dir("token");
    let file = dir.join("nested").join("token");
    let both = server_token(Some(TOKEN), Some(&file)).unwrap_err();
    assert_eq!(both.to_string(), "use either a control token or a control token file, not both");

    // A missing file is created with the generated token, readable by its owner only.
    let created = server_token(None, Some(&file)).unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), format!("{created}\n"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    }
    #[cfg(windows)]
    {
        use craft_platform::owner_only;
        let sddl = owner_only::sddl_of(&file).unwrap();
        assert_eq!(owner_only::foreign_access(&sddl, &owner_only::current_user_sid().unwrap()), None, "{sddl}");
    }
    assert_eq!(server_token(None, Some(&file)).unwrap(), created);

    // An existing file's content is trimmed and lower-cased.
    std::fs::write(&file, format!("  {}\n\n", TOKEN.to_uppercase())).unwrap();
    assert_eq!(server_token(None, Some(&file)).unwrap(), TOKEN);
    let (flags, env) = names();
    assert_eq!(client_token(None, Some(&file), &flags, &env).unwrap(), TOKEN);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o640)).unwrap();
        let err = server_token(None, Some(&file)).unwrap_err().to_string();
        assert!(err.starts_with("I/O: ") && err.contains("readable by group or others (mode 640)"), "{err}");
    }
    let _ = std::fs::remove_dir_all(&dir);

    assert_eq!(
        client_token(None, None, &flags, &env).unwrap_err().to_string(),
        "bridge mode needs --control-token, --control-token-file, PHOTOCRAFT_CONTROL_TOKEN, or PHOTOCRAFT_CONTROL_TOKEN_FILE"
    );
}

// An unauthenticated connection's reads succeed while its deadline is ahead, however much it sends, and fail once the
// deadline has passed even with input waiting; after `authenticated` the deadline no longer applies.
#[trial]
fn the_authentication_deadline_holds_whatever_the_client_sends() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mut client = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (server, _) = listener.accept().unwrap();
    server.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let start = Instant::now();
    let at = std::sync::Arc::new(std::sync::Mutex::new(start));
    let read_at = std::sync::Arc::clone(&at);
    let clock: DeadlineClock = std::sync::Arc::new(move || *read_at.lock().unwrap());
    let mut stream = AuthDeadlineStream::with_clock(server.try_clone().unwrap(), Duration::from_secs(10), clock);
    let mut byte = [0];
    // Blank lines and partial frames, each read while the deadline is ahead.
    for (step, sent) in [b"\n", b" ", b"{", b"\n"].into_iter().enumerate() {
        *at.lock().unwrap() = start + Duration::from_secs(3 * step as u64);
        client.write_all(sent).unwrap();
        assert_eq!(stream.read(&mut byte).unwrap(), 1, "read {step} is before the deadline");
    }
    *at.lock().unwrap() = start + Duration::from_secs(10);
    client.write_all(b"\n").unwrap();
    let late = stream.read(&mut byte).unwrap_err();
    assert_eq!(late.kind(), std::io::ErrorKind::TimedOut, "the input sent did not move the deadline: {late}");

    stream.authenticated().unwrap();
    *at.lock().unwrap() = start + Duration::from_secs(60);
    assert_eq!(stream.read(&mut byte).unwrap(), 1, "an authenticated connection reads past the deadline");
}

// A token file create that runs out of time fails with its own error, even when it left a file at
// the path: that file is not read as another process's. A create that another process beat to the
// path reads that process's token.
#[trial]
fn a_token_file_create_that_runs_out_of_time_is_an_error() {
    let dir = scratch_dir("token-limit");
    let file = dir.join("token");
    let late = |p: &Path, _: &str| {
        std::fs::write(p, "partial").unwrap();
        Err(std::io::Error::new(std::io::ErrorKind::TimedOut, format!("{}: powershell.exe did not finish within 10 s and was ended", p.display())))
    };
    let err = server_token_with(None, Some(&file), late).unwrap_err().to_string();
    assert!(err.starts_with("I/O: ") && err.ends_with("did not finish within 10 s and was ended"), "{err}");
    std::fs::remove_file(&file).unwrap();
    let beaten = |p: &Path, _: &str| {
        create_token_file(p, TOKEN).unwrap();
        Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "the file already exists"))
    };
    assert_eq!(server_token_with(None, Some(&file), beaten).unwrap(), TOKEN);
    let _ = std::fs::remove_dir_all(&dir);
}

#[trial]
fn a_token_file_create_error_is_returned_even_when_it_left_a_valid_token() {
    let dir = scratch_dir("token-create-error");
    let file = dir.join("token");
    let create = |p: &Path, _: &str| {
        create_token_file(p, TOKEN).unwrap();
        Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "token create failed"))
    };
    assert_eq!(server_token_with(None, Some(&file), create), Err(AutomationError::Io("token create failed".into())));
    // Without a file at the path, the create had no free temporary name.
    std::fs::remove_file(&file).unwrap();
    let create = |_: &Path, _: &str| Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "no free name"));
    assert_eq!(server_token_with(None, Some(&file), create), Err(AutomationError::Io("no free name".into())));
    let _ = std::fs::remove_dir_all(&dir);
}

#[trial]
fn a_token_file_create_that_finds_the_winners_file_reads_its_token() {
    let dir = scratch_dir("token-create-race");
    let file = dir.join("token");
    let create = |p: &Path, _: &str| {
        create_token_file(p, TOKEN).unwrap();
        create_token_file(p, &"f".repeat(TOKEN_HEX_LEN))
    };
    assert_eq!(server_token_with(None, Some(&file), create).unwrap(), TOKEN);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), format!("{TOKEN}\n"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The agent link removes a refused token file only when it was there before the create.
#[trial]
fn an_empty_file_of_the_winner_is_not_taken_for_an_earlier_token_file() {
    let dir = scratch_dir("token-create-race-empty");
    let file = dir.join("token");
    let create = |p: &Path, _: &str| {
        create_token_file(p, "").unwrap();
        Err(std::io::ErrorKind::AlreadyExists.into())
    };
    let error = server_token_classified_with(None, Some(&file), create).unwrap_err();
    assert!(error.creating && error.lost_create);
    assert_eq!(error.kind, Some(std::io::ErrorKind::AlreadyExists));
    assert!(matches!(error.error, AutomationError::BadRequest(_)), "{:?}", error.error);
    let error = server_token_classified_with(None, Some(&file), |_, _| Ok(())).unwrap_err();
    assert!(!error.creating && !error.lost_create);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The agent link tries again later when another process made the file first, also when a read of that file fails with an
/// I/O error of its own. Bytes that are not text give one on Unix.
#[trial]
fn a_failed_read_of_the_winners_file_still_says_that_the_create_was_lost() {
    let dir = scratch_dir("token-create-race-unreadable");
    let file = dir.join("token");
    let create = |p: &Path, _: &str| {
        create_token_file(p, "").unwrap();
        std::fs::write(p, [0xff, 0xfe]).unwrap();
        Err(std::io::ErrorKind::AlreadyExists.into())
    };
    let error = server_token_classified_with(None, Some(&file), create).unwrap_err();
    assert!(error.creating && error.lost_create);
    #[cfg(unix)]
    assert_eq!(error.kind, Some(std::io::ErrorKind::InvalidData));
    assert_eq!(std::fs::read(&file).unwrap(), [0xff, 0xfe]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[trial]
fn a_token_file_failure_retains_its_io_kind_without_changing_the_public_error() {
    let dir = scratch_dir("token-error-kind");
    for kind in [std::io::ErrorKind::TimedOut, std::io::ErrorKind::PermissionDenied] {
        let file = dir.join(format!("{kind:?}"));
        let error = server_token_classified_with(None, Some(&file), |_, _| Err(std::io::Error::new(kind, "token create failed"))).unwrap_err();
        assert_eq!(error.kind, Some(kind));
        assert!(error.creating && !error.lost_create);
        assert_eq!(error.error, AutomationError::Io("token create failed".into()));
    }
    let _ = std::fs::remove_dir_all(&dir);
}
