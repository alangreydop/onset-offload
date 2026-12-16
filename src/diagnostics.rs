//! Crash/error diagnostics. A field tool that dies mid-shoot must leave a trail
//! the operator can send. We install a panic hook that appends a record to a log
//! file in the app data dir (best-effort, never panicking itself) while preserving
//! the default stderr behavior. Footage operations are unaffected — this only
//! records what already went wrong.

use std::io::Write;
use std::path::{Path, PathBuf};

/// The diagnostics log file: `<app data dir>/logs/diagnostics.log`.
pub fn log_path() -> PathBuf {
    crate::branding::data_dir()
        .join("logs")
        .join("diagnostics.log")
}

/// Format one panic into a single log record. Pure → unit-testable.
pub fn format_panic_record(now: &str, payload: &str, location: Option<&str>) -> String {
    format!(
        "[{now}] PANIC at {}: {payload}\n",
        location.unwrap_or("unknown")
    )
}

/// Append a line to the diagnostics log (best-effort).
pub fn append(line: &str) {
    append_to(&log_path(), line);
}

/// Append a line to `path`, creating parent dirs. Swallows all errors so a logging
/// failure can never take down the app. Path-injected → unit-testable, no env.
fn append_to(path: &Path, line: &str) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = f.write_all(line.as_bytes());
    }
}

fn panic_payload(info: &std::panic::PanicHookInfo<'_>) -> String {
    if let Some(s) = info.payload().downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = info.payload().downcast_ref::<String>() {
        s.clone()
    } else {
        "<non-string panic>".to_string()
    }
}

/// Install the panic hook once at startup (main()). Records every panic to the
/// diagnostics log, then chains to the previous hook so the default stderr message
/// still prints.
pub fn install_panic_logger() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()));
        let record = format_panic_record(
            &crate::common::now_iso_seconds_tz(),
            &panic_payload(info),
            location.as_deref(),
        );
        append(&record);
        previous(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_panic_record_is_one_line_with_location() {
        let r = format_panic_record("2026-06-16T12:00:00+02:00", "boom", Some("src/x.rs:4:2"));
        assert_eq!(
            r,
            "[2026-06-16T12:00:00+02:00] PANIC at src/x.rs:4:2: boom\n"
        );
        // missing location falls back to "unknown"
        assert!(format_panic_record("t", "boom", None).contains("PANIC at unknown: boom"));
    }

    #[test]
    fn append_to_creates_and_appends() {
        // Path-injected → no process-global env, so this never races the branding
        // data_dir test in the same lib-test process.
        let tmp = tempfile::tempdir().unwrap();
        let log = tmp.path().join("logs").join("diagnostics.log");
        append_to(&log, "[t] PANIC at x: hello\n");
        append_to(&log, "[t] PANIC at y: world\n"); // appends, not truncates
        let body = std::fs::read_to_string(&log).unwrap();
        assert!(body.contains("hello") && body.contains("world"));
    }

    #[test]
    fn log_path_lives_under_logs() {
        assert!(log_path().ends_with("logs/diagnostics.log"));
    }
}
