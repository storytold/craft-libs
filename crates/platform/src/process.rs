//! Bounded asynchronous output capture for native one-shot helpers.

/// Captures successful UTF-8 stdout of at most 8192 bytes; stdin and stderr are null.
/// Returns `None` on a spawn/read/exit/UTF-8 error, oversized output, timeout, or a timeout
/// that cannot form a deadline. The deadline starts when this future is first polled, before
/// spawning; an operating-system spawn call itself is not preemptible.
///
/// Dropping the future or reaching its timeout kills the owned child; async-process reaps it.
/// This does not supervise descendants: a caller that starts them must own their lifetime too.
pub async fn capture(program: &std::path::Path, args: &[&str], timeout: std::time::Duration) -> Option<String> {
    let mut command = async_process::Command::new(program);
    command.args(args);
    capture_command(command, timeout).await
}

// The fixture can set its working directory through the OS, without putting a path in a shell
// command. Public capture and the fixture share every limit and child-lifetime/deadline check.
async fn capture_command(mut command: async_process::Command, timeout: std::time::Duration) -> Option<String> {
    use futures_lite::io::AsyncReadExt;
    use std::process::Stdio;
    let deadline = std::time::Instant::now().checked_add(timeout)?;
    if std::time::Instant::now() >= deadline {
        return None;
    }
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true).reap_on_drop(true).spawn().ok()?;
    let stdout = child.stdout.take()?;
    futures_lite::future::or(
        // Expiration wins when the timer and completion are ready on the same poll.
        async {
            async_io::Timer::at(deadline).await;
            None
        },
        async {
            let mut bytes = Vec::new();
            stdout.take(8193).read_to_end(&mut bytes).await.ok()?;
            if bytes.len() > 8192 {
                return None;
            }
            if !child.status().await.ok()?.success() {
                return None;
            }
            let output = String::from_utf8(bytes).ok()?;
            // Reading, reaping or decoding may itself cross the deadline in this poll.
            (std::time::Instant::now() < deadline).then_some(output)
        },
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_lite::future::{block_on, race};
    use std::io::Write;
    use std::time::Duration;

    const TIMEOUT: Duration = Duration::from_secs(5);

    async fn script(script: &str, timeout: Duration) -> Option<String> {
        #[cfg(windows)]
        {
            let program = std::env::var_os("COMSPEC").map(std::path::PathBuf::from).unwrap_or_else(|| "cmd.exe".into());
            capture(&program, &["/D", "/Q", "/C", script], timeout).await
        }
        #[cfg(unix)]
        {
            capture(std::path::Path::new("/bin/sh"), &["-c", script], timeout).await
        }
    }

    fn bytes(bytes: &[u8]) -> std::io::Result<Option<String>> {
        let dir = crate::temp::TempDir::new("craft-platform-capture space & % ! ^")?;
        let mut file = dir.create("stdout.bin")?.1;
        file.write_all(bytes)?;
        drop(file);
        #[cfg(windows)]
        {
            // Only a fixed leaf name enters CMD; the OS sets the directory, including metacharacters.
            // TYPE writes the fixture bytes to redirected stdout; /D disables AutoRun.
            let program = std::env::var_os("COMSPEC").map(std::path::PathBuf::from).unwrap_or_else(|| "cmd.exe".into());
            let mut command = async_process::Command::new(program);
            command.current_dir(dir.path()).args(["/D", "/Q", "/C", "type", "stdout.bin"]);
            Ok(block_on(capture_command(command, TIMEOUT)))
        }
        #[cfg(unix)]
        {
            let path = dir.path().join("stdout.bin");
            let path = path.to_str().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "capture fixture path is not UTF-8"))?;
            Ok(block_on(capture(std::path::Path::new("/bin/cat"), &[path], TIMEOUT)))
        }
    }

    #[test]
    fn successful_output_keeps_its_utf8_and_line_endings() -> std::io::Result<()> {
        let text = "captured \u{03bb}\r\n";
        assert_eq!(bytes(text.as_bytes())?, Some(text.into()));
        assert_eq!(bytes(&[0xff])?, None, "successful non-UTF-8 stdout is not text");
        Ok(())
    }

    #[test]
    fn output_at_the_limit_is_kept_and_overflow_is_refused() -> std::io::Result<()> {
        assert_eq!(bytes(&vec![b'x'; 8192])?, Some("x".repeat(8192)));
        assert_eq!(bytes(&vec![b'x'; 8193])?, None);
        Ok(())
    }

    #[test]
    fn a_failed_exit_does_not_return_partial_output() {
        #[cfg(windows)]
        let command = "echo partial & exit /b 7";
        #[cfg(unix)]
        let command = "printf partial; exit 7";
        assert_eq!(block_on(script(command, TIMEOUT)), None);
    }

    #[test]
    fn a_running_child_is_stopped_at_its_deadline() {
        #[cfg(windows)]
        let command = "for /L %i in (0,0,1) do @rem";
        #[cfg(unix)]
        let command = "while :; do :; done";
        let timeout = Duration::from_millis(50);
        let started = std::time::Instant::now();
        let completed = block_on(race(async { (true, script(command, timeout).await) }, async {
            // Bound the test even if the capture deadline is accidentally removed.
            async_io::Timer::after(TIMEOUT).await;
            (false, None)
        }));
        assert_eq!(completed, (true, None));
        assert!(started.elapsed() >= timeout, "the helper must be stopped by the deadline, not fail immediately");
    }

    #[test]
    fn an_unrepresentable_deadline_refuses_a_valid_command() {
        // The finite call proves this is a real successful program, not a spawn-error tautology.
        assert_eq!(block_on(script("echo captured", TIMEOUT)).map(|s| s.trim_end().to_string()), Some("captured".into()));
        assert_eq!(block_on(script("echo captured", Duration::MAX)), None);
        assert_eq!(block_on(script("echo captured", Duration::ZERO)), None, "an already expired deadline refuses a valid command");
    }
}
