//! Detener un job en curso.
//! One test function on purpose: the runner's job map and queue are process
//! globals, so the two phases must not interleave with each other.
#![cfg(unix)]

use std::time::{Duration, Instant};

use onset_offload::server::runner::{
    any_job_running, enqueue_or_start, get_job, queue_paused, queued_jobs, resume_queue,
    start_command_job, stop_job, EnqueueResult,
};

fn wait_until(limit: Duration, mut ready: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < limit {
        if ready() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    ready()
}

fn group_alive(pgid: i32) -> bool {
    unsafe { libc::killpg(pgid, 0) == 0 }
}

fn sh(script: &str) -> Vec<String> {
    vec!["/bin/sh".into(), "-c".into(), script.into()]
}

#[test]
fn stop_kills_the_whole_process_tree_and_pauses_the_queue() {
    // --- phase 1: R2 — the job's grandchildren die with it -------------------
    // `sleep 300 &` twice: children of the shell, grandchildren of the job's
    // wrapper (caffeinate on macOS). Killing only the direct child would leave
    // them copying — the "orphan still writing".
    let id = start_command_job(sh("sleep 300 & sleep 300 & wait"), None);
    assert!(
        wait_until(Duration::from_secs(5), || get_job(&id)["pid"]
            .as_u64()
            .is_some()),
        "the runner records the job's process group"
    );
    let pgid = get_job(&id)["pid"].as_u64().unwrap() as i32;
    assert!(group_alive(pgid));

    stop_job(&id).unwrap();
    assert!(
        wait_until(Duration::from_secs(6), || !group_alive(pgid)),
        "the whole process group is gone within 6 s"
    );
    assert!(
        wait_until(Duration::from_secs(3), || get_job(&id)["status"]
            == "cancelled"),
        "status: {}",
        get_job(&id)["status"]
    );
    // Stopping again is harmless.
    assert!(stop_job(&id).is_ok());

    // --- phase 2: R3 — after a stop the queue waits for the operator --------
    resume_queue();
    let running = start_command_job(sh("sleep 300"), None);
    assert!(wait_until(Duration::from_secs(5), || get_job(&running)
        ["pid"]
        .as_u64()
        .is_some()));
    match enqueue_or_start("siguiente ingesta".to_string(), sh("sleep 0.1"), None) {
        EnqueueResult::Queued(1) => {}
        other => panic!("expected the second job queued, got {other:?}"),
    }
    stop_job(&running).unwrap();
    assert!(wait_until(Duration::from_secs(6), || get_job(&running)
        ["status"]
        == "cancelled"));
    std::thread::sleep(Duration::from_millis(500));
    assert!(queue_paused(), "a stop pauses the queue");
    assert_eq!(
        queued_jobs(),
        vec!["siguiente ingesta".to_string()],
        "nothing auto-started"
    );
    assert!(!any_job_running());

    resume_queue();
    assert!(!queue_paused());
    assert!(
        wait_until(Duration::from_secs(3), || queued_jobs().is_empty()),
        "resuming starts the queued job"
    );
}
