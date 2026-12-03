"""Pause the test helper between its native submission and terminal protocol reply."""
from pathlib import Path
src = Path("crates/print/src/spool/isolated.rs")
body = src.read_text(encoding="utf-8")
needle = "    emit(&Event::Done(result)).map_err(Failure::unknown)"
assert body.count(needle) == 1
barrier = """    if result.is_ok()
        && let Some(path) = std::env::var_os("CRAFT_QA_PAUSE_BEFORE_RECEIPT")
    {
        std::fs::write(path, std::process::id().to_string()).map_err(before_start)?;
        // The disposable queue controller ends this test worker after checking its identity.
        std::thread::sleep(std::time::Duration::from_secs(120));
    }
"""
src.write_bytes(body.replace(needle, barrier + needle).encode("utf-8"))
