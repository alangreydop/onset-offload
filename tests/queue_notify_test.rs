//! The queue while the end-of-job notice is being sent. Its own file, because
//! the queue and the data folder are shared by the whole process.
#![cfg(unix)]
use std::time::{Duration, Instant};

use onset_offload::server::config::{load_config, save_config};
use onset_offload::server::runner::{
    any_job_running, enqueue_or_start, get_job, queued_jobs, start_command_job, EnqueueResult,
};
use serde_json::json;

fn wait_until(limit: Duration, ready: impl Fn() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < limit {
        if ready() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    ready()
}

fn sh(script: &str) -> Vec<String> {
    vec!["/bin/sh".into(), "-c".into(), script.into()]
}

#[test]
fn a_slow_notice_never_lets_two_jobs_run_at_once() {
    let data = tempfile::tempdir().unwrap();
    std::env::set_var("ONSET_DATA_DIR", data.path());
    let mut config = load_config();
    config["notify_on"] = json!(true);
    config["notify_webhook"] = json!("");
    config["notify_cmd"] = json!("sleep 1");
    save_config(&config).unwrap();

    // Each job fails if another one is inside at the same time.
    let busy = data.path().join("busy");
    let job = |seconds: &str| {
        sh(&format!(
            "mkdir '{0}' || exit 7; sleep {seconds}; rmdir '{0}'",
            busy.display()
        ))
    };
    let EnqueueResult::Started(first) = enqueue_or_start("1".into(), job("0.2"), None) else {
        panic!("the first job did not start");
    };
    assert_eq!(
        enqueue_or_start("2".into(), job("1.5"), None),
        EnqueueResult::Queued(1)
    );
    assert!(wait_until(Duration::from_secs(10), || {
        get_job(&first)["status"] == "finished"
    }));

    // The notice is still being sent. The next job already holds the place.
    assert!(any_job_running(), "nothing holds the queue");
    let third = enqueue_or_start("3".into(), job("0.2"), None);
    assert_eq!(third, EnqueueResult::Queued(1));

    // A job that cannot even start must not leave the queue stuck behind it.
    // (A NUL makes the launch itself fail; a missing program would not, because
    // on macOS `caffeinate` is what gets launched.)
    let missing = vec!["/nonexistent\0engine".to_string()];
    enqueue_or_start("4".into(), missing, None);
    enqueue_or_start("5".into(), job("0.1"), None);
    assert!(
        wait_until(Duration::from_secs(20), || {
            queued_jobs().is_empty() && !any_job_running()
        }),
        "still waiting: {:?}",
        queued_jobs()
    );
    assert!(!busy.exists());

    let last = start_command_job(sh("true"), None);
    assert!(wait_until(Duration::from_secs(5), || {
        get_job(&last)["status"] == "finished"
    }));
}
