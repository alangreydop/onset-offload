//! Background jobs: builds the CLI arguments, runs the engine as a subprocess,
//! and tracks progress, queueing, cancellation and notifications.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::server::config::{load_config, preset_by_id};
use crate::server::paths::normalize_destination_path;

pub const SYNC_TIMEOUT_SECONDS: u64 = 20;
pub const TOOL_PATH_PREFIXES: [&str; 6] = [
    "/opt/homebrew/bin",
    "/usr/local/bin",
    "/usr/bin",
    "/bin",
    "/usr/sbin",
    "/sbin",
];

/// Settled (finished/failed) jobs kept in memory; older ones are pruned so a
/// long field session (many intakes/uploads) cannot grow the map unbounded.
const MAX_SETTLED_JOBS: usize = 50;

fn jobs() -> &'static Mutex<HashMap<String, Value>> {
    static JOBS: OnceLock<Mutex<HashMap<String, Value>>> = OnceLock::new();
    JOBS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Lock the jobs map, recovering from a poisoned lock instead of panicking:
/// if a worker thread panicked mid-update the map is still structurally valid
/// (at worst one job's output is truncated), and the alternative — every later
/// UI poll panicking on `expect` — takes the whole app down mid-shoot.
fn lock_jobs() -> MutexGuard<'static, HashMap<String, Value>> {
    jobs().lock().unwrap_or_else(PoisonError::into_inner)
}

/// Drop the oldest settled (non-"running") jobs beyond `max_settled`, by the
/// monotonic `seq` each job carries. Running jobs are never pruned.
pub fn prune_finished_jobs(jobs: &mut HashMap<String, Value>, max_settled: usize) {
    let mut settled: Vec<(u64, String)> = jobs
        .iter()
        .filter(|(_, job)| job.get("status").and_then(Value::as_str) != Some("running"))
        .map(|(id, job)| {
            (
                job.get("seq").and_then(Value::as_u64).unwrap_or(0),
                id.clone(),
            )
        })
        .collect();
    if settled.len() <= max_settled {
        return;
    }
    settled.sort_unstable();
    for (_, id) in settled.iter().take(settled.len() - max_settled) {
        jobs.remove(id);
    }
}

fn str_value(data: &Value, key: &str) -> String {
    data.get(key)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("")
        .to_string()
}

fn bool_value(data: &Value, key: &str) -> bool {
    data.get(key).and_then(|v| v.as_bool()).unwrap_or(false)
}

/// PATH with the bundled-tool prefixes prepended (dedup, preserved order).
///
/// El separador de LISTA de PATH es ':' en Unix y ';' en Windows, y los prefijos
/// Unix (Homebrew/usr) no existen en Windows. Antes esto hacía `split(':')` /
/// `join(':')` a pelo: en Windows partía "C:\Tools;C:\Windows" por los dos-puntos
/// de la letra de unidad, dejando el helper de ffmpeg fuera del PATH del hijo —
/// `doctor` lo veía "missing" y abortaba el card-intake (auditoría B12,
/// 2026-07-09). `split_paths`/`join_paths` usan el separador correcto por
/// plataforma y no tocan las letras de unidad.
pub fn workflow_path_env(current: &str) -> String {
    #[cfg(not(windows))]
    let mut parts: Vec<PathBuf> = TOOL_PATH_PREFIXES.iter().map(PathBuf::from).collect();
    #[cfg(windows)]
    let mut parts: Vec<PathBuf> = Vec::new();
    for dir in std::env::split_paths(current) {
        if !dir.as_os_str().is_empty() && !parts.contains(&dir) {
            parts.push(dir);
        }
    }
    std::env::join_paths(parts)
        .map(|joined| joined.to_string_lossy().into_owned())
        .unwrap_or_else(|_| current.to_string())
}

fn base_args(data: &Value) -> Vec<String> {
    let mut args = Vec::new();
    for (key, flag) in [
        ("source", "--source"),
        ("root", "--root"),
        ("root2", "--root2"),
    ] {
        let raw = str_value(data, key);
        let value = if key == "root" || key == "root2" {
            normalize_destination_path(&raw)
        } else {
            raw
        };
        if !value.is_empty() {
            args.push(flag.to_string());
            args.push(value);
        }
    }
    args
}

fn identity_args(data: &Value) -> Vec<String> {
    let media_kind = {
        let value = str_value(data, "media_kind");
        if value.is_empty() {
            "camera".to_string()
        } else {
            value
        }
    };
    vec![
        "--date".into(),
        str_value(data, "date"),
        "--episode-block".into(),
        str_value(data, "episode_block"),
        "--day".into(),
        str_value(data, "day"),
        "--unit".into(),
        str_value(data, "unit"),
        "--media-kind".into(),
        media_kind,
        "--camera".into(),
        str_value(data, "camera"),
    ]
}

/// Arguments (after the binary path) for a card-intake run.
pub fn card_intake_args(data: &Value) -> Vec<String> {
    let media_kind = str_value(data, "media_kind");
    let media_kind = if media_kind.is_empty() {
        "camera".to_string()
    } else {
        media_kind
    };
    let roll = {
        let value = str_value(data, "roll");
        if value.is_empty() {
            "auto".to_string()
        } else {
            value
        }
    };
    let proxy_profile = {
        let value = str_value(data, "proxy_profile");
        if value.is_empty() {
            "editorial".to_string()
        } else {
            value
        }
    };
    let mut args = vec!["workflow".to_string(), "card-intake".to_string()];
    args.extend(base_args(data));
    args.extend(identity_args(data));
    args.push("--roll".into());
    args.push(roll);
    args.push("--proxy-profile".into());
    args.push(proxy_profile);
    if bool_value(data, "copy_plan_b") {
        args.push("--copy-plan-b".into());
    }
    if bool_value(data, "asc_mhl") {
        args.push("--asc-mhl".into());
    }
    if bool_value(data, "make_proxies") && media_kind != "sound" {
        args.push("--make-proxies".into());
    }
    if bool_value(data, "pdf") && media_kind != "sound" {
        args.push("--pdf".into());
    }
    if bool_value(data, "force") {
        args.push("--force".into());
    }
    if bool_value(data, "keep_root_order") {
        args.push("--keep-root-order".into());
    }
    // opt-in source re-read after copy (degrading card/reader).
    if bool_value(data, "verify_source") {
        args.push("--verify-source".into());
    }
    args
}

/// The four day-level identity flags shared by day-sync-prep, transcribe-sound,
/// release-check (no media-kind/camera, unlike `identity_args`).
fn day_identity_args(data: &Value) -> Vec<String> {
    vec![
        "--date".into(),
        str_value(data, "date"),
        "--episode-block".into(),
        str_value(data, "episode_block"),
        "--day".into(),
        str_value(data, "day"),
        "--unit".into(),
        str_value(data, "unit"),
    ]
}

pub fn day_sync_prep_args(data: &Value) -> Vec<String> {
    let mut args = vec!["workflow".to_string(), "day-sync-prep".to_string()];
    args.extend(base_args(data));
    args.extend(day_identity_args(data));
    args.extend([
        "--xml-format".into(),
        "fcp7".into(),
        "--fps".into(),
        "auto".into(),
    ]);
    args
}

/// Args for the standalone "Crear proxys" action: day-level proxy generation
/// over the rolls already on disk. Carries the destination roots (normalized)
/// and the day identity, but never `--source` — the engine reads each on-disk
/// `Camera_Media/<roll>` per root.
pub fn make_proxies_args(data: &Value) -> Vec<String> {
    let mut args = vec!["workflow".to_string(), "make-proxies".to_string()];
    for (key, flag) in [("root", "--root"), ("root2", "--root2")] {
        let value = normalize_destination_path(&str_value(data, key));
        if !value.is_empty() {
            args.push(flag.to_string());
            args.push(value);
        }
    }
    args.extend(day_identity_args(data));
    let profile = {
        let value = str_value(data, "proxy_profile");
        if value.is_empty() {
            "editorial".to_string()
        } else {
            value
        }
    };
    args.push("--profile".into());
    args.push(profile);
    if bool_value(data, "force") {
        args.push("--force".into());
    }
    args
}

pub fn transcribe_sound_args(data: &Value) -> Vec<String> {
    let mut args = vec!["workflow".to_string(), "transcribe-sound".to_string()];
    args.extend(base_args(data));
    args.extend(day_identity_args(data));
    args
}

pub fn release_check_args(data: &Value) -> Vec<String> {
    let mut args = vec!["workflow".to_string(), "release-check".to_string()];
    args.extend(base_args(data));
    args.extend(day_identity_args(data));
    args
}

pub fn release_verify_args(data: &Value) -> Vec<String> {
    let mut args = vec!["workflow".to_string(), "release-verify".to_string()];
    args.extend(base_args(data));
    args.extend(day_identity_args(data));
    if std::path::Path::new(&str_value(data, "source")).is_dir() {
        // The card is compared too, so its roll and kind are needed.
        for (key, flag, default) in [
            ("media_kind", "--media-kind", "camera"),
            ("roll", "--roll", "auto"),
        ] {
            let value = str_value(data, key);
            args.push(flag.into());
            args.push(if value.is_empty() {
                default.into()
            } else {
                value
            });
        }
    } else if let Some(at) = args.iter().position(|arg| arg == "--source") {
        // The card is no longer mounted: the discs can still be checked, but
        // without `--source` the result does not unlock its release.
        args.drain(at..at + 2);
    }
    args
}

pub fn plan_args(data: &Value) -> Vec<String> {
    let roll = {
        let value = str_value(data, "roll");
        if value.is_empty() {
            "auto".to_string()
        } else {
            value
        }
    };
    let mut args = vec!["workflow".to_string(), "plan".to_string()];
    args.extend(base_args(data));
    args.extend(identity_args(data));
    args.push("--roll".into());
    args.push(roll);
    // The app's plan preview always shows measured disk speeds.
    args.push("--probe-speed".into());
    args
}

pub fn doctor_args(data: &Value) -> Vec<String> {
    let mut args = vec!["workflow".to_string(), "doctor".to_string()];
    args.extend(base_args(data));
    args
}

pub fn next_roll_args(data: &Value) -> Vec<String> {
    let mut args = vec!["workflow".to_string(), "next-roll".to_string()];
    args.extend(base_args(data));
    args.extend(identity_args(data));
    args
}

fn self_exe() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from("onset-offload"))
}

/// Run the engine synchronously with timeout, sanitized output.
pub fn run_sync(args: &[String], timeout_seconds: u64) -> Value {
    let started = Instant::now();
    let path_env = workflow_path_env(&std::env::var("PATH").unwrap_or_default());
    let child = Command::new(self_exe())
        .args(args)
        .env("PATH", path_env)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(Stdio::null())
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(err) => {
            return json!({
                "ok": false,
                "returncode": Value::Null,
                "output": format!("ERROR: {err}"),
                "elapsed": 0.0,
                "cmd": args,
            });
        }
    };
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let read_handle = std::thread::spawn(move || {
        use std::io::Read;
        let mut out = String::new();
        let mut err = String::new();
        if let Some(mut stdout) = stdout {
            let _ = stdout.read_to_string(&mut out);
        }
        if let Some(mut stderr) = stderr {
            let _ = stderr.read_to_string(&mut err);
        }
        (out, err)
    });
    let deadline = Duration::from_secs(timeout_seconds);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let (out, err) = read_handle.join().unwrap_or_default();
                let combined: Vec<String> =
                    [out, err].into_iter().filter(|p| !p.is_empty()).collect();
                let output = combined.join("\n");
                return json!({
                    "ok": status.success(),
                    "returncode": status.code(),
                    "output": output,
                    "elapsed": (started.elapsed().as_secs_f64() * 100.0).round() / 100.0,
                    "cmd": args,
                });
            }
            Ok(None) => {
                if started.elapsed() > deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let (out, err) = read_handle.join().unwrap_or_default();
                    let combined: Vec<String> =
                        [out, err].into_iter().filter(|p| !p.is_empty()).collect();
                    let partial = combined.join("\n");
                    return json!({
                        "ok": false,
                        "returncode": Value::Null,
                        "output": crate::strings::trf(
                            "engine.preflight_timeout",
                            &[
                                ("seconds", &timeout_seconds.to_string()),
                                ("partial", &partial),
                            ],
                        ),
                        "elapsed": (started.elapsed().as_secs_f64() * 100.0).round() / 100.0,
                        "cmd": args,
                    });
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(err) => {
                return json!({
                    "ok": false,
                    "returncode": Value::Null,
                    "output": format!("ERROR: {err}"),
                    "elapsed": (started.elapsed().as_secs_f64() * 100.0).round() / 100.0,
                    "cmd": args,
                });
            }
        }
    }
}

pub fn plan_response(data: &Value) -> Value {
    let result = run_sync(&plan_args(data), 30);
    if result.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        return json!({"ok": false, "output": result.get("output").cloned().unwrap_or(json!(""))});
    }
    let output = result.get("output").and_then(|v| v.as_str()).unwrap_or("");
    match serde_json::from_str::<Value>(output.trim()) {
        Ok(plan) => json!({"ok": true, "plan": plan, "elapsed": result.get("elapsed")}),
        Err(_) => json!({"ok": false, "output": output}),
    }
}

/// First `log:` line = the PRIMARY root's workflow log, so the desktop
/// metadata lands next to it. (The Python original scanned in reverse and
/// filed it next to the BACKUP's log — a 2026-06-11 finding kept for parity
/// until ; this is a deliberate divergence from that quirk.)
pub fn parse_workflow_log_path(output: &str) -> Option<PathBuf> {
    for line in output.lines() {
        if let Some(rest) = line.strip_prefix("log: ") {
            return Some(PathBuf::from(rest.trim()));
        }
    }
    None
}

pub fn write_desktop_metadata(data: &Value, job: &Value) -> Option<PathBuf> {
    let output = job.get("output").and_then(|v| v.as_str()).unwrap_or("");
    let log_path = parse_workflow_log_path(output)?;
    let preset = preset_by_id(data.get("preset").and_then(|p| p.as_str()));
    let tags: Vec<String> = str_value(data, "tags")
        .split(',')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect();
    let or_default = |key: &str, default: &str| {
        let value = str_value(data, key);
        if value.is_empty() {
            default.to_string()
        } else {
            value
        }
    };
    let payload = json!({
        "generated_at": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Micros, true),
        "app": crate::branding::app_name(),
        "preset": {
            "id": preset["id"],
            "name": preset["name"],
            "tags": tags,
        },
        "project": {
            "date": str_value(data, "date"),
            "episode_block": str_value(data, "episode_block"),
            "day": str_value(data, "day"),
            "unit": str_value(data, "unit"),
            "media_kind": or_default("media_kind", "camera"),
            "camera": str_value(data, "camera"),
            "roll": or_default("roll", "auto"),
            "proxy_profile": or_default("proxy_profile", "editorial"),
        },
        "operator": str_value(data, "operator"),
        "notes": str_value(data, "notes"),
        "paths": {
            "source": str_value(data, "source"),
            "root": str_value(data, "root"),
            "root2": str_value(data, "root2"),
        },
        "checks": {
            "copy_plan_b": bool_value(data, "copy_plan_b"),
            "asc_mhl": bool_value(data, "asc_mhl"),
            "make_proxies": bool_value(data, "make_proxies"),
            "pdf": bool_value(data, "pdf"),
            "force": bool_value(data, "force"),
        },
        "job": {
            "id": job.get("id"),
            "status": job.get("status"),
            "returncode": job.get("returncode"),
            "elapsed": job.get("elapsed"),
            "cmd": job.get("cmd"),
        },
    });
    let metadata_path = log_path.with_file_name("desktop_job_metadata.json");
    std::fs::write(
        &metadata_path,
        serde_json::to_string_pretty(&payload).unwrap_or_default(),
    )
    .ok()?;
    Some(metadata_path)
}

fn new_job_id() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!(
        "{:012x}",
        (nanos as u64)
            .wrapping_mul(0x9E3779B97F4A7C15)
            .wrapping_add(count)
            & 0xFFFF_FFFF_FFFF
    )
}

pub fn get_job(job_id: &str) -> Value {
    let jobs = lock_jobs();
    jobs.get(job_id)
        .cloned()
        .unwrap_or_else(|| json!({"status": "missing", "output": "Job no encontrado"}))
}

/// True if any background job is currently running. The native window's
/// CloseGuard (gui.rs) calls this in-process — same JOBS map the server writes —
/// to warn before closing mid copy/upload, mirroring the PySide6 host.
pub fn any_job_running() -> bool {
    let jobs = lock_jobs();
    jobs.values()
        .any(|job| job.get("status").and_then(Value::as_str) == Some("running"))
}

/// The id of the single currently-running job, if any (lets the GUI
/// re-attach to a job it never explicitly started — a chained queued job
/// begins inside the settling worker thread, so its id is otherwise never
/// handed back to the caller). At most one job is ever "running" at a time
/// by design: the serial queue plus the existing "blocked while a job is
/// active" gate on every other action.
pub fn running_job_id() -> Option<String> {
    let jobs = lock_jobs();
    jobs.iter()
        .find(|(_, job)| job.get("status").and_then(Value::as_str) == Some("running"))
        .map(|(id, _)| id.clone())
}

/// A frozen intake waiting for the current job to settle. `cmd` is
/// already fully built at enqueue time — changing the route in the UI
/// afterward never touches what's queued.
pub struct QueuedJob {
    pub label: String,
    pub cmd: Vec<String>,
    pub metadata: Option<Value>,
}

/// Outcome of [`enqueue_or_start`]: either the job started immediately, or it
/// was appended to the queue at the given 1-based position.
#[derive(Debug, PartialEq, Eq)]
pub enum EnqueueResult {
    Started(String),
    Queued(usize),
}

fn queue() -> &'static Mutex<VecDeque<QueuedJob>> {
    static QUEUE: OnceLock<Mutex<VecDeque<QueuedJob>>> = OnceLock::new();
    QUEUE.get_or_init(|| Mutex::new(VecDeque::new()))
}

fn lock_queue() -> MutexGuard<'static, VecDeque<QueuedJob>> {
    queue().lock().unwrap_or_else(PoisonError::into_inner)
}

/// Held while deciding what runs next: "is anything running?" and the start,
/// or the end of a job and the start of the next one, are a single step. Taken
/// before the jobs and queue locks, never while holding them.
fn lock_turn() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Start the next queued job, unless a stop paused the queue (R3: a wrong disk
/// or date usually repeats in the next intake).
fn start_next(turn: &MutexGuard<'static, ()>) {
    if queue_paused() {
        return;
    }
    let next = lock_queue().pop_front();
    if let Some(next) = next {
        start_in_turn(turn, next.cmd, next.metadata);
    }
}

/// Start `cmd` now if nothing else is running, otherwise append it to the
/// serial queue. V1 is called ONLY for the "Ingestar" action —
/// every other action stays gated on "no job running" as before, since a
/// serial queue is only proven safe for repeated card-intakes:
/// same-camera auto-roll intakes are only safe run one at a time.
pub fn enqueue_or_start(label: String, cmd: Vec<String>, metadata: Option<Value>) -> EnqueueResult {
    let turn = lock_turn();
    if any_job_running() {
        let mut q = lock_queue();
        q.push_back(QueuedJob {
            label,
            cmd,
            metadata,
        });
        EnqueueResult::Queued(q.len())
    } else {
        EnqueueResult::Started(start_in_turn(&turn, cmd, metadata))
    }
}

/// Labels of the jobs currently waiting in the queue, front to back — for the
/// GUI's "En cola" list.
pub fn queued_jobs() -> Vec<String> {
    lock_queue().iter().map(|job| job.label.clone()).collect()
}

/// Remove the queued job at `index` (0-based, matching `queued_jobs()`'s
/// order), if present. Out-of-range is a silent no-op.
pub fn cancel_queued(index: usize) {
    let mut q = lock_queue();
    if index < q.len() {
        q.remove(index);
    }
}

/// Route a raw engine stdout line: a `PROGRESO <json>` line whose remainder
/// parses as valid JSON is applied to `job["progress"]` and consumed (`true`,
/// never appended to the visible log). Anything else — including a line that
/// merely starts with the word "PROGRESO" as free text but isn't valid JSON —
/// is left for the caller to treat as a normal output line (`false`).
pub fn apply_progress_line(job: &mut Value, line: &str) -> bool {
    let Some(rest) = line.strip_prefix("PROGRESO ") else {
        return false;
    };
    match serde_json::from_str::<Value>(rest.trim()) {
        Ok(progress) => {
            job["progress"] = progress;
            true
        }
        Err(_) => false,
    }
}

/// Human label for a job, derived from its command's workflow/tools
/// subcommand (`cmd[2]`, after the binary path and "workflow"/"tools").
/// avoids threading a new parameter through every job-starting
/// call site — the command itself already names the action.
fn job_action_label(cmd: &[String]) -> &'static str {
    use crate::strings::tr;
    match cmd.get(2).map(String::as_str).unwrap_or("") {
        // Claves propias donde el label de job difiere del boton de la GUI
        // ("Ingesta" vs "Ingestar", "Subir a S3" vs "Subir jornada a S3");
        // el resto reutiliza las claves action.* de la tabla de la GUI.
        "card-intake" => tr("engine.job.card_intake"),
        "make-proxies" => tr("action.make_proxies"),
        "day-sync-prep" => tr("action.day_sync_prep"),
        "transcribe-sound" => tr("action.transcribe_sound"),
        "release-check" => tr("action.release_check"),
        "release-verify" => tr("action.release_verify"),
        _ => "Onset-Offload",
    }
}

fn flag_value<'a>(cmd: &'a [String], flag: &str) -> Option<&'a str> {
    cmd.iter()
        .position(|a| a == flag)
        .and_then(|i| cmd.get(i + 1))
        .map(String::as_str)
}

/// Extract the "(X.XX GB)" segment from the `total_bytes: N (X.XX GB)` line
/// `offload::ingest`'s CLI wrapper prints — absent on jobs that never copy
/// (day-level checks/uploads), in which case the caller just omits it.
fn extract_total_gb(output: &str) -> Option<&str> {
    output.lines().find_map(|line| {
        let rest = line.strip_prefix("total_bytes: ")?;
        let start = rest.find('(')?;
        let end = rest.find(')')?;
        (start < end).then(|| &rest[start + 1..end])
    })
}

fn format_duration(seconds: f64) -> String {
    let total = seconds.max(0.0).round() as u64;
    let (m, s) = (total / 60, total % 60);
    if m > 0 {
        format!("{m}m {s}s")
    } else {
        format!("{s}s")
    }
}

/// Build the notify-on-settle payload for a finished/failed job:
/// `{"title", "status", "message", "job_id"}`. Pure — no I/O, fully
/// unit-testable. The message's subject is the roll being worked (from
/// `--roll` in the job's `cmd`, when not "auto") or else `action_label`; GB
/// is included only when the engine's own output reported it.
pub fn notification_payload(job: &Value, action_label: &str) -> Value {
    let status = job
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("finished")
        .to_string();
    let cmd: Vec<String> = job
        .get("cmd")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let output = job.get("output").and_then(Value::as_str).unwrap_or("");
    let subject = flag_value(&cmd, "--roll")
        .filter(|roll| *roll != "auto")
        .unwrap_or(action_label);
    let verb = match status.as_str() {
        "finished" => crate::strings::tr("engine.notify.verified"),
        "cancelled" => crate::strings::tr("engine.notify.cancelled"),
        _ => crate::strings::tr("engine.notify.failed"),
    };
    let elapsed = job.get("elapsed").and_then(Value::as_f64).unwrap_or(0.0);
    let mut parts = vec![format!("{subject} {verb}")];
    if let Some(gb) = extract_total_gb(output) {
        parts.push(gb.to_string());
    }
    parts.push(format_duration(elapsed));
    json!({
        "title": crate::branding::app_name(),
        "status": status,
        "message": parts.join(" · "),
        "job_id": job.get("id").cloned().unwrap_or(Value::Null),
    })
}

/// Fire `notifier` exactly once when `job` has settled (`finished`/`failed`),
/// never while `running`. The real webhook/`notify_cmd` transport
/// (`dispatch_notification`) is a separate fn wired at the call site — this
/// one stays pure and injectable for tests.
pub fn notify_settled(job: &Value, action_label: &str, notifier: impl Fn(Value)) {
    let status = job.get("status").and_then(Value::as_str).unwrap_or("");
    if status != "finished" && status != "failed" {
        return;
    }
    notifier(notification_payload(job, action_label));
}

/// The webhook as a plain web address. Like curl, an address without a scheme
/// means http. Anything else (`file://`...) is refused.
fn webhook_url(webhook: &str) -> Result<String, String> {
    let lower = webhook.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Ok(webhook.to_string());
    }
    if webhook.contains("://") || webhook.starts_with(['-', '@']) {
        return Err(crate::strings::tr("engine.notify.webhook_not_http").to_string());
    }
    Ok(format!("http://{webhook}"))
}

/// curl arguments for the notice. `-q` first: no curl config file takes part.
/// The address goes behind `--url`, so it is never read as an option.
fn webhook_args(webhook: &str, body: &str) -> Result<Vec<String>, String> {
    let url = webhook_url(webhook)?;
    let fixed = [
        "-q",
        "-sS",
        "-m",
        "10",
        "--proto",
        "=http,https",
        "-X",
        "POST",
        "-H",
        "Content-Type: application/json",
        "--data-raw",
        body,
        "--url",
        &url,
    ];
    Ok(fixed.map(str::to_string).to_vec())
}

/// Real notify-on-settle transport: POST `payload` to
/// `notify_webhook` via a `curl` subprocess (works with ntfy/Slack/Discord
/// given the right URL) and/or run `notify_cmd` with the payload in
/// `$ONSET_NOTIFY_JSON`. Returns any transport error messages (Spanish, for
/// the job log) — a notification failure NEVER fails the job itself.
fn dispatch_notification(config: &Value, payload: &Value) -> Vec<String> {
    let mut errors = Vec::new();
    let webhook = config
        .get("notify_webhook")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if !webhook.is_empty() {
        let sent = webhook_args(webhook, &payload.to_string())
            .map_err(std::io::Error::other)
            .and_then(|args| {
                Command::new("/usr/bin/curl")
                    .args(args)
                    .stdout(Stdio::null())
                    .stderr(Stdio::piped())
                    .output()
            });
        match sent {
            Ok(out) if out.status.success() => {}
            Ok(out) => errors.push(crate::strings::trf(
                "engine.notify.webhook_failed",
                &[("err", String::from_utf8_lossy(&out.stderr).trim())],
            )),
            Err(err) => errors.push(crate::strings::trf(
                "engine.notify.webhook_failed",
                &[("err", &err.to_string())],
            )),
        }
    }
    let notify_cmd = config
        .get("notify_cmd")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if !notify_cmd.is_empty() {
        match Command::new("/bin/sh")
            .arg("-c")
            .arg(notify_cmd)
            .env("ONSET_NOTIFY_JSON", payload.to_string())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
        {
            Ok(out) if out.status.success() => {}
            Ok(out) => errors.push(crate::strings::trf(
                "engine.notify.command_failed",
                &[("err", String::from_utf8_lossy(&out.stderr).trim())],
            )),
            Err(err) => errors.push(crate::strings::trf(
                "engine.notify.command_failed",
                &[("err", &err.to_string())],
            )),
        }
    }
    errors
}

/// Generic background job: spawn `cmd` (cmd[0] is
/// the binary, cmd[1..] the args), stream sanitized stdout/stderr into the jobs
/// map, and on success write desktop metadata when `metadata` is provided
/// (card-intake does; the day-level jobs do not). Returns the job id at once.
/// mientras haya un job vivo la
/// maquina no puede dormirse — un DIT cerrando la tapa o el ahorro de energia
/// en bateria a mitad de una copia de 400 GB pausa el IO en el mejor caso. En
/// macOS el argv del SPAWN se envuelve con `/usr/bin/caffeinate -dims`
/// (display/idle/disk/system): la assertion de energia vive y muere con el
/// proceso del job, sin estado que limpiar. Solo afecta al spawn — el `cmd`
/// guardado en el job queda sin envolver porque `job_action_label` indexa
/// `cmd[2]` y la UI muestra el comando tal cual.
pub fn keep_awake_argv(cmd: Vec<String>) -> Vec<String> {
    #[cfg(target_os = "macos")]
    {
        if std::path::Path::new("/usr/bin/caffeinate").exists() {
            let mut wrapped = vec!["/usr/bin/caffeinate".to_string(), "-dims".to_string()];
            wrapped.extend(cmd);
            return wrapped;
        }
    }
    cmd
}

pub fn start_command_job(cmd: Vec<String>, metadata: Option<Value>) -> String {
    start_in_turn(&lock_turn(), cmd, metadata)
}

fn start_in_turn(
    _turn: &MutexGuard<'static, ()>,
    cmd: Vec<String>,
    metadata: Option<Value>,
) -> String {
    let job_id = new_job_id();
    {
        static JOB_SEQ: AtomicU64 = AtomicU64::new(1);
        let seq = JOB_SEQ.fetch_add(1, Ordering::Relaxed);
        let mut jobs = lock_jobs();
        prune_finished_jobs(&mut jobs, MAX_SETTLED_JOBS);
        jobs.insert(
            job_id.clone(),
            json!({
                "id": job_id,
                "status": "running",
                "returncode": Value::Null,
                "output": format!(
                    "Comando:\n{}\n\n",
                    cmd.iter()
                        .map(|part| serde_json::to_string(part).unwrap_or_default())
                        .collect::<Vec<_>>()
                        .join(" ")
                ),
                "started": Instant::now().elapsed().as_secs_f64(),
                "seq": seq,
                "cmd": cmd.clone(),
                "metadata": metadata.clone(),
            }),
        );
    }
    let worker_id = job_id.clone();
    std::thread::spawn(move || {
        let started = Instant::now();
        // R4 (SDD_ABORTAR_VOLCADO): photograph the jornada's write scopes
        // BEFORE the intake can write anything, so it can be undone exactly.
        let snapshot = card_intake_snapshot(&worker_id, &cmd);
        if let Some(path) = &snapshot {
            let mut jobs = lock_jobs();
            if let Some(job) = jobs.get_mut(&worker_id) {
                job["snapshot"] = json!(path.to_string_lossy());
            }
        }
        let path_env = workflow_path_env(&std::env::var("PATH").unwrap_or_default());
        let mut cmd = cmd;
        if let Some(path) = &snapshot {
            cmd.push("--job-claim".into());
            cmd.push(crate::undo::claim_path(path).to_string_lossy().into_owned());
        }
        let spawn_argv = keep_awake_argv(cmd.clone());
        let mut command = Command::new(&spawn_argv[0]);
        command
            .args(&spawn_argv[1..])
            .env("PATH", path_env)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .stdin(Stdio::null());
        // R2: the job leads its own process group, so Detener reaches every
        // descendant (caffeinate → onset-offload → ffmpeg …).
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        let child = command.spawn();
        let mut child = match child {
            Ok(child) => child,
            Err(err) => {
                let turn = lock_turn();
                let mut jobs = lock_jobs();
                if let Some(job) = jobs.get_mut(&worker_id) {
                    job["status"] = json!("failed");
                    job["output"] = json!(format!("ERROR: {err}"));
                }
                drop(jobs);
                if let Some(path) = &snapshot {
                    let _ = crate::undo::mark_settled(path, "failed");
                }
                start_next(&turn);
                return;
            }
        };
        lock_pids().insert(worker_id.clone(), child.id());
        {
            let mut jobs = lock_jobs();
            if let Some(job) = jobs.get_mut(&worker_id) {
                job["pid"] = json!(child.id());
            }
        }
        use std::io::{BufRead, BufReader};
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let stderr_handle = std::thread::spawn(move || {
            let mut buffer = String::new();
            if let Some(stderr) = stderr {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    buffer.push_str(&line);
                    buffer.push('\n');
                }
            }
            buffer
        });
        if let Some(stdout) = stdout {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let mut jobs = lock_jobs();
                if let Some(job) = jobs.get_mut(&worker_id) {
                    if !apply_progress_line(job, &line) {
                        let current = job["output"].as_str().unwrap_or("").to_string();
                        job["output"] = json!(current + &line + "\n");
                    }
                }
            }
        }
        let stderr_text = stderr_handle.join().unwrap_or_default();
        let status = child.wait();
        lock_pids().remove(&worker_id);
        let returncode = status.as_ref().ok().and_then(|s| s.code());
        let success = status.map(|s| s.success()).unwrap_or(false);
        // The next job starts in the same step that ends this one, before the
        // metadata and the notice, which can take seconds.
        let turn = lock_turn();
        let job_snapshot = {
            let mut jobs = lock_jobs();
            // Re-insert if the entry vanished (defensive vs pruning/poison recovery)
            // so the final status is never lost.
            let job = jobs
                .entry(worker_id.clone())
                .or_insert_with(|| json!({"id": worker_id, "status": "running", "output": ""}));
            if !stderr_text.is_empty() {
                let current = job["output"].as_str().unwrap_or("").to_string();
                job["output"] = json!(current + &stderr_text);
            }
            job["returncode"] = json!(returncode);
            let stop_requested = job
                .get("stop_requested")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            job["status"] = json!(if stop_requested {
                "cancelled"
            } else if success {
                "finished"
            } else {
                "failed"
            });
            job["elapsed"] = json!((started.elapsed().as_secs_f64() * 100.0).round() / 100.0);
            job.clone()
        };
        let settled = job_snapshot["status"]
            .as_str()
            .unwrap_or("failed")
            .to_string();
        if let Some(path) = &snapshot {
            let _ = crate::undo::mark_settled(path, &settled);
        }
        start_next(&turn);
        drop(turn);
        if settled == "finished" {
            if let Some(meta) = metadata.as_ref() {
                if let Some(metadata_path) = write_desktop_metadata(meta, &job_snapshot) {
                    let mut jobs = lock_jobs();
                    if let Some(job) = jobs.get_mut(&worker_id) {
                        let current = job["output"].as_str().unwrap_or("").to_string();
                        job["output"] =
                            json!(format!("{current}metadata: {}\n", metadata_path.display()));
                    }
                }
            }
        }
        // Notify-on-settle: re-read the config fresh rather than
        // branch on `metadata` (day-level jobs pass `None`) — every job kind
        // gets the same up-to-date notify_on/notify_webhook/notify_cmd.
        let notify_config = load_config();
        if notify_config
            .get("notify_on")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            let action_label = job_action_label(&cmd);
            notify_settled(&job_snapshot, action_label, |payload| {
                let errors = dispatch_notification(&notify_config, &payload);
                if !errors.is_empty() {
                    let mut jobs = lock_jobs();
                    if let Some(job) = jobs.get_mut(&worker_id) {
                        let current = job["output"].as_str().unwrap_or("").to_string();
                        job["output"] = json!(format!("{current}{}\n", errors.join("\n")));
                    }
                }
            });
        }
    });
    job_id
}

/// Snapshot for a card-intake command (R4); `None` for any other job or when
/// the command lacks what the jornada is built from.
fn card_intake_snapshot(job_id: &str, cmd: &[String]) -> Option<PathBuf> {
    let (Some("workflow"), Some("card-intake")) = (
        cmd.get(1).map(String::as_str),
        cmd.get(2).map(String::as_str),
    ) else {
        return None;
    };
    let roots: Vec<PathBuf> = ["--root", "--root2"]
        .iter()
        .filter_map(|flag| flag_value(cmd, flag))
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .collect();
    let shootday = crate::workflow::shootday_slug(
        flag_value(cmd, "--date")?,
        flag_value(cmd, "--episode-block")?,
        flag_value(cmd, "--day")?,
        flag_value(cmd, "--unit")?,
    )
    .ok()?;
    let layout = crate::project::Project::load(&crate::project::project_path()).layout;
    let snapshot = crate::undo::take_snapshot(
        job_id,
        &crate::undo::intake_scopes(&roots, &shootday, &layout),
    );
    let path = crate::undo::snapshot_path(job_id);
    crate::undo::save_snapshot(&snapshot, &path).ok()?;
    Some(path)
}

/// Process-group ids of the running jobs (each job leads its own group).
fn lock_pids() -> MutexGuard<'static, HashMap<String, u32>> {
    static PIDS: OnceLock<Mutex<HashMap<String, u32>>> = OnceLock::new();
    PIDS.get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

static QUEUE_PAUSED: AtomicBool = AtomicBool::new(false);

/// True after a Detener until the operator resumes the queue (R3).
pub fn queue_paused() -> bool {
    QUEUE_PAUSED.load(Ordering::SeqCst)
}

/// "Reanudar cola": unpause and, if nothing is running, start the next job.
pub fn resume_queue() {
    let turn = lock_turn();
    QUEUE_PAUSED.store(false, Ordering::SeqCst);
    if !any_job_running() {
        start_next(&turn);
    }
}

/// Detener (R1/R2): stop a running job and everything it launched. SIGTERM to
/// the job's process group; whatever is still alive 5 s later gets SIGKILL.
/// The job settles as `cancelled` and the queue pauses. Idempotent: stopping a
/// job that already settled is a no-op.
pub fn stop_job(job_id: &str) -> Result<(), String> {
    let turn = lock_turn();
    {
        let mut jobs = lock_jobs();
        match jobs.get_mut(job_id) {
            Some(job) if job.get("status").and_then(Value::as_str) == Some("running") => {
                job["stop_requested"] = json!(true);
            }
            Some(_) => return Ok(()),
            None => return Err(format!("no existe el trabajo {job_id}")),
        }
    }
    QUEUE_PAUSED.store(true, Ordering::SeqCst);
    drop(turn);
    let pid = lock_pids().get(job_id).copied();
    if let Some(pid) = pid {
        terminate_process_group(pid);
    }
    Ok(())
}

#[cfg(unix)]
fn terminate_process_group(pgid: u32) {
    let pgid = pgid as libc::pid_t;
    unsafe {
        libc::killpg(pgid, libc::SIGTERM);
    }
    std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if unsafe { libc::killpg(pgid, 0) } != 0 {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        unsafe {
            libc::killpg(pgid, libc::SIGKILL);
        }
    });
}

#[cfg(not(unix))]
fn terminate_process_group(pid: u32) {
    // No process groups: `taskkill /T` walks and kills the whole child tree.
    let _ = Command::new("taskkill")
        .args(["/T", "/F", "/PID", &pid.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// Full command (binary + args) for a card-intake run, frozen once and passed
/// to `enqueue_or_start` — the only caller, from the GUI's
/// "Ingestar" button, which starts it immediately or queues it depending on
/// whether a job is already running.
pub fn card_intake_cmd(data: &Value) -> Vec<String> {
    let mut cmd = vec![self_exe().to_string_lossy().to_string()];
    cmd.extend(card_intake_args(data));
    cmd
}

/// Start a `onset-offload workflow ...` background job (no desktop metadata): used by
/// day-sync-prep, transcribe-sound, release-check.
pub fn engine_job(args: Vec<String>) -> String {
    let mut cmd = vec![self_exe().to_string_lossy().to_string()];
    cmd.extend(args);
    start_command_job(cmd, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Answers one request and returns what it received.
    fn one_request_server() -> (u16, std::thread::JoinHandle<String>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut got = Vec::new();
            let mut block = [0; 4096];
            while !String::from_utf8_lossy(&got).contains("\"hola\"") {
                let n = stream.read(&mut block).unwrap();
                assert!(n > 0, "the request ended early");
                got.extend_from_slice(&block[..n]);
            }
            let reply = "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            stream.write_all(reply.as_bytes()).unwrap();
            String::from_utf8(got).unwrap()
        });
        (port, seen)
    }

    #[cfg(unix)]
    #[test]
    fn a_webhook_is_only_ever_a_web_address() {
        let dir = tempfile::tempdir().unwrap();
        let secret = dir.path().join("secret.txt");
        let stolen = dir.path().join("stolen.txt");
        std::fs::write(&secret, "secret").unwrap();
        let rc = dir.path().join("rc");
        let lines = format!(
            "url = \"file://{}\"\noutput = \"{}\"\n",
            secret.display(),
            stolen.display()
        );
        std::fs::write(&rc, lines).unwrap();
        for webhook in [
            format!("-K{}", rc.display()),
            format!("@{}", rc.display()),
            format!("file://{}", secret.display()),
        ] {
            let errors = dispatch_notification(&json!({"notify_webhook": webhook}), &json!({}));
            assert_eq!(errors.len(), 1, "{webhook}: {errors:?}");
            assert!(!stolen.exists(), "{webhook} wrote a local file");
        }

        // A good address still works, with and without its scheme.
        for scheme in ["http://", ""] {
            let (port, seen) = one_request_server();
            let webhook = format!("{scheme}127.0.0.1:{port}/aviso");
            let payload = json!({"message": "hola"});
            let errors = dispatch_notification(&json!({"notify_webhook": webhook}), &payload);
            assert_eq!(errors, Vec::<String>::new());
            assert!(seen.join().unwrap().starts_with("POST /aviso "));
        }
    }

    #[test]
    fn jobs_lock_recovers_from_poison_instead_of_panicking() {
        // Poison the global jobs mutex the way a crashed worker would:
        // panic while holding the guard.
        let _ = std::thread::spawn(|| {
            let _guard = jobs().lock().unwrap();
            panic!("poison the jobs lock on purpose");
        })
        .join();
        // Every accessor must keep working after the poison.
        assert_eq!(get_job("no-such-job")["status"], "missing");
        assert!(!any_job_running());
        let mut jobs = lock_jobs();
        jobs.insert(
            "post-poison".into(),
            json!({"status": "finished", "seq": 1}),
        );
        drop(jobs);
        assert_eq!(get_job("post-poison")["status"], "finished");
    }
}
