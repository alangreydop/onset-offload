//! Pure native-UI contracts used by the egui host and by tests. Keep route
//! mutation and action selection here so the window code stays thin.

use serde_json::{json, Value};

use crate::server::{
    config::apply_preset,
    detect::{apply_source_identity, detect_source_identity_for},
    paths::normalize_destination_path,
    runner::{
        card_intake_args, day_sync_prep_args, doctor_args, make_proxies_args, next_roll_args,
        plan_args, release_check_args, release_verify_args, transcribe_sound_args,
    },
};

pub const LOCATION_REFRESH_INTERVAL: std::time::Duration = std::time::Duration::from_secs(4);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeAction {
    Doctor,
    NextRoll,
    Plan,
    Ingest,
    MakeProxies,
    DaySyncPrep,
    TranscribeSound,
    ReleaseCheck,
    ReleaseVerify,
}

impl NativeAction {
    pub fn label(self) -> &'static str {
        crate::strings::tr(match self {
            NativeAction::Doctor => "action.doctor",
            NativeAction::NextRoll => "action.next_roll",
            NativeAction::Plan => "action.plan",
            NativeAction::Ingest => "action.ingest",
            NativeAction::MakeProxies => "action.make_proxies",
            NativeAction::DaySyncPrep => "action.day_sync_prep",
            NativeAction::TranscribeSound => "action.transcribe_sound",
            NativeAction::ReleaseCheck => "action.release_check",
            NativeAction::ReleaseVerify => "action.release_verify",
        })
    }

    pub fn runner_args(self, config: &Value) -> Vec<String> {
        match self {
            NativeAction::Doctor => doctor_args(config),
            NativeAction::NextRoll => next_roll_args(config),
            NativeAction::Plan => plan_args(config),
            NativeAction::Ingest => card_intake_args(config),
            NativeAction::MakeProxies => make_proxies_args(config),
            NativeAction::DaySyncPrep => day_sync_prep_args(config),
            NativeAction::TranscribeSound => transcribe_sound_args(config),
            NativeAction::ReleaseCheck => release_check_args(config),
            NativeAction::ReleaseVerify => release_verify_args(config),
        }
    }

    pub fn is_background(self) -> bool {
        matches!(
            self,
            NativeAction::Ingest
                | NativeAction::MakeProxies
                | NativeAction::DaySyncPrep
                | NativeAction::TranscribeSound
                | NativeAction::ReleaseCheck
                | NativeAction::ReleaseVerify
        )
    }
}

const REQUIRED_ACTIONS: [NativeAction; 9] = [
    NativeAction::Doctor,
    NativeAction::NextRoll,
    NativeAction::Plan,
    NativeAction::Ingest,
    NativeAction::MakeProxies,
    NativeAction::DaySyncPrep,
    NativeAction::TranscribeSound,
    NativeAction::ReleaseCheck,
    NativeAction::ReleaseVerify,
];

pub fn required_actions() -> &'static [NativeAction] {
    &REQUIRED_ACTIONS
}

pub fn required_action_labels() -> Vec<&'static str> {
    REQUIRED_ACTIONS.iter().map(|a| a.label()).collect()
}

/// Parsed pre-ingest plan model rendered by the native GUI.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlanRoot {
    pub role: String,
    pub root: String,
    pub exists: bool,
    pub writable: bool,
    pub roll_dir: String,
    pub report_dir: String,
    pub sync_dir: String,
    pub free_gb: Option<f64>,
    pub fits_source: Option<bool>,
    pub write_speed_mbps: Option<f64>,
    /// statfs type name of the destination ("apfs", "exfat", "msdos", …).
    pub fstype: Option<String>,
    /// whether the source's largest file fits this filesystem's
    /// per-file cap (FAT32 = 4 GiB - 1). `None` = unknown fstype or no source.
    pub largest_file_fits: Option<bool>,
    /// camera-card marker found in the destination (DCIM,
    /// XDROOT, …) — the roles are probably reversed. Warning, never a block.
    pub card_structure: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub shootday: String,
    pub media_kind: String,
    pub camera: String,
    pub roll: String,
    pub source_gb: Option<f64>,
    /// size of the single largest source file, for the FAT32
    /// per-file cap warning.
    pub largest_file_gb: Option<f64>,
    /// Card-signatures table: WHOSE card the source is ("Sony · XAVC S"),
    /// identified from its on-card structure. `None` = not identified.
    pub source_card: Option<String>,
    /// Garantía #1: the source is the INTERIOR of a card — (label of the
    /// card, its root path). Ingesting it loses sidecars/audio.
    pub source_inside_card: Option<(String, String)>,
    pub roots: Vec<PlanRoot>,
}

impl Plan {
    /// Parse the JSON plan emitted by `workflow::build_plan` / `plan_response`.
    pub fn from_value(value: &Value) -> Option<Self> {
        let shootday = value.get("shootday")?.as_str()?.to_string();
        let media_kind = value.get("media_kind")?.as_str()?.to_string();
        let camera = value.get("camera")?.as_str()?.to_string();
        let roll = value.get("roll")?.as_str()?.to_string();
        let source_gb = value.get("source_gb").and_then(|v| v.as_f64());
        let roots = value.get("roots")?.as_array()?;
        let roots = roots
            .iter()
            .map(|r| PlanRoot {
                role: r
                    .get("role")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                root: r
                    .get("root")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                exists: r.get("exists").and_then(|v| v.as_bool()).unwrap_or(false),
                writable: r.get("writable").and_then(|v| v.as_bool()).unwrap_or(false),
                roll_dir: r
                    .get("roll_dir")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                report_dir: r
                    .get("report_dir")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                sync_dir: r
                    .get("sync_dir")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                free_gb: r.get("free_gb").and_then(|v| v.as_f64()),
                fits_source: r.get("fits_source").and_then(|v| v.as_bool()),
                write_speed_mbps: r.get("write_speed_mbps").and_then(|v| v.as_f64()),
                fstype: r
                    .get("fstype")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string()),
                largest_file_fits: r.get("largest_file_fits").and_then(|v| v.as_bool()),
                card_structure: r
                    .get("card_structure")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string()),
            })
            .collect();
        Some(Self {
            shootday,
            media_kind,
            camera,
            roll,
            source_gb,
            largest_file_gb: value.get("largest_file_gb").and_then(|v| v.as_f64()),
            source_card: value
                .get("source_card")
                .and_then(|c| c.get("label"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
            source_inside_card: value.get("source_inside_card").and_then(|c| {
                Some((
                    c.get("label")?.as_str()?.to_string(),
                    c.get("card_root")?.as_str()?.to_string(),
                ))
            }),
            roots,
        })
    }

    /// Return true when any field used by `plan_args` differs between two configs.
    pub fn is_stale(&self, config: &Value) -> bool {
        let get = |key: &str| config.get(key).and_then(|v| v.as_str()).unwrap_or("");
        let date = get("date");
        let episode_block = get("episode_block");
        let day = get("day");
        let unit = get("unit");
        let camera = get("camera");
        let roll = get("roll");
        let root = get("root");
        let root2 = get("root2");
        let media_kind = get("media_kind");

        let expected_shootday = match crate::workflow::shootday_slug(date, episode_block, day, unit)
        {
            Ok(s) => s,
            Err(_) => return true,
        };
        if self.shootday != expected_shootday {
            return true;
        }
        if self.camera != camera {
            return true;
        }
        // With roll "auto" (or blank — same treatment as the Jornada roll
        // field) the plan carries the RESOLVED roll, which can never equal
        // the literal "auto"; comparing them flagged every fresh auto plan
        // as stale and left the "recalcula el plan" warning permanently lit.
        // Only an explicit manual roll that differs marks staleness. (The
        // old "auto → {roll}" escape hatch matched a plan format the engine
        // stopped emitting in June 2026 — dead code that hid this bug.)
        let roll_is_auto = roll.eq_ignore_ascii_case("auto") || roll.is_empty();
        if !roll_is_auto && self.roll != roll {
            return true;
        }
        let roots_match = self
            .roots
            .iter()
            .map(|r| r.root.as_str())
            .eq([root, root2].iter().filter(|s| !s.is_empty()).copied());
        if !roots_match {
            return true;
        }
        if self.media_kind != media_kind {
            return true;
        }
        false
    }
}

/// One clip's row in the "Revisión de clips" panel: filename plus
/// whatever review state already exists for it, and the thumbnail path
/// (relative to the CameraReport report dir) IF the roll has already been
/// reported — `load_review_rows` falls back to listing the OCF roll dir
/// directly when it hasn't.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReviewClipRow {
    pub filename: String,
    pub thumbnail: Option<String>,
    pub circle: bool,
    pub rating: u8,
    pub note: String,
}

/// `PlanRoot.report_dir` (from `workflow::report_dir`) is already the
/// ROLL-level directory (parent of the `CameraReport` report subdir) — this is
/// just a named accessor so callers don't have to know that fact.
pub fn review_roll_dir(root: &PlanRoot) -> std::path::PathBuf {
    std::path::PathBuf::from(&root.report_dir)
}

/// The actual generated-report directory `report::default_output` returns —
/// where `Report Data/data.json` and the thumbnails live.
pub fn review_report_dir(root: &PlanRoot) -> std::path::PathBuf {
    review_roll_dir(root).join("CameraReport")
}

/// Build the review rows for one root's roll: prefers the report's own
/// `data.json` (thumbnails already generated by `report::build_report`);
/// falls back to listing the OCF roll dir directly when no report exists
/// yet (item 4 — review must not depend on the report
/// existing). Either way, an existing `review.json` is merged in so
/// reopening the panel never loses prior circles/ratings/notes.
pub fn load_review_rows(root: &PlanRoot) -> Vec<ReviewClipRow> {
    let data_path = review_report_dir(root)
        .join("Report Data")
        .join("data.json");
    let mut rows: Vec<ReviewClipRow> = std::fs::read_to_string(&data_path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|report| report.get("media").and_then(Value::as_array).cloned())
        .map(|media| {
            media
                .iter()
                .filter_map(|item| {
                    let filename = item.get("filename")?.as_str()?.to_string();
                    let thumbnail = item
                        .get("thumbnail")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    Some(ReviewClipRow {
                        filename,
                        thumbnail,
                        circle: false,
                        rating: 0,
                        note: String::new(),
                    })
                })
                .collect()
        })
        .unwrap_or_else(|| {
            let mut names: Vec<String> = std::fs::read_dir(&root.roll_dir)
                .map(|entries| {
                    entries
                        .filter_map(|e| e.ok())
                        .filter(|e| e.path().is_file())
                        .filter_map(|e| e.file_name().to_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            names.sort();
            names
                .into_iter()
                .map(|filename| ReviewClipRow {
                    filename,
                    thumbnail: None,
                    circle: false,
                    rating: 0,
                    note: String::new(),
                })
                .collect()
        });

    let review = crate::review::Review::load(&review_roll_dir(root).join("review.json"));
    for row in &mut rows {
        if let Some(clip) = review.clips.get(&row.filename) {
            row.circle = clip.circle;
            row.rating = clip.rating;
            row.note.clone_from(&clip.note);
        }
    }
    rows
}

/// Persist `rows` into the roll-level `review.json`, merging against
/// whatever is already on disk (`Review::merge`) so a concurrent edit from
/// another session/root is never silently dropped.
pub fn save_review_rows(root: &PlanRoot, rows: &[ReviewClipRow]) -> std::io::Result<()> {
    let path = review_roll_dir(root).join("review.json");
    let mut review = crate::review::Review::load(&path);
    let mut edit = crate::review::Review::default();
    for row in rows {
        edit.clips.insert(
            row.filename.clone(),
            crate::review::ClipReview {
                circle: row.circle,
                rating: row.rating,
                note: row.note.clone(),
            },
        );
    }
    review.merge(&edit);
    review.save(&path)
}

/// Args for `onset-offload report apply-review --report-dir <report_dir>` — the
/// same job-arg-builder pattern as the other builders in `runner.rs`.
pub fn apply_review_args(root: &PlanRoot) -> Vec<String> {
    vec![
        "report".to_string(),
        "apply-review".to_string(),
        "--report-dir".to_string(),
        review_report_dir(root).to_string_lossy().to_string(),
    ]
}

/// Real job progress, parsed from the `PROGRESO` JSON the runner
/// stashes at `job["progress"]` — replaces the old decorative fixed bar.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Progress {
    pub stage: String,
    pub file: String,
    pub file_index: u64,
    pub file_count: u64,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub mbps: f64,
    pub eta_seconds: u64,
}

impl Progress {
    /// `None` unless at least `stage` is present — a job with no progress yet
    /// (or an unrelated JSON blob) should not render a fake bar.
    pub fn from_value(value: &Value) -> Option<Self> {
        let stage = value.get("stage")?.as_str()?.to_string();
        Some(Self {
            stage,
            file: value
                .get("file")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            file_index: value.get("file_index").and_then(Value::as_u64).unwrap_or(0),
            file_count: value.get("file_count").and_then(Value::as_u64).unwrap_or(0),
            bytes_done: value.get("bytes_done").and_then(Value::as_u64).unwrap_or(0),
            bytes_total: value
                .get("bytes_total")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            mbps: value.get("mbps").and_then(Value::as_f64).unwrap_or(0.0),
            eta_seconds: value
                .get("eta_seconds")
                .and_then(Value::as_u64)
                .unwrap_or(0),
        })
    }

    /// `bytes_done / bytes_total`, 0.0 when the total isn't known yet.
    pub fn fraction(&self) -> f32 {
        if self.bytes_total == 0 {
            0.0
        } else {
            (self.bytes_done as f64 / self.bytes_total as f64) as f32
        }
    }

    /// "1.8 GB/s" above 1000 MB/s, "812 MB/s" below.
    pub fn mbps_label(&self) -> String {
        if self.mbps >= 1000.0 {
            format!("{:.1} GB/s", self.mbps / 1000.0)
        } else {
            format!("{:.0} MB/s", self.mbps)
        }
    }

    /// "~2 min" at/above 60s, "~45s" below.
    pub fn eta_label(&self) -> String {
        if self.eta_seconds >= 60 {
            format!("~{} min", (self.eta_seconds as f64 / 60.0).round() as u64)
        } else {
            format!("~{}s", self.eta_seconds)
        }
    }
}

pub fn visible_control_labels() -> Vec<&'static str> {
    vec![
        "Medio original",
        "Copia principal",
        "Copia de seguridad",
        "Medios y almacenamiento",
        "Jornada",
        "Preflight",
        "Siguiente roll",
        "Revisar plan",
        "Ingestar",
        "Crear proxys",
        "Reiniciar sesión",
        "Preparar sync jornada",
        "Transcribir sonido",
        "Release check",
        "Card Release Gate",
        "Liberar tarjeta",
        "Avisar al terminar",
        "Webhook de avisos",
    ]
}

pub fn assign_source(config: Value, source: &str) -> Value {
    assign_source_for(config, source, &[])
}

/// [`assign_source`] for a project with its own camera names.
pub fn assign_source_for(mut config: Value, source: &str, cameras: &[String]) -> Value {
    let source = source.trim().to_string();
    config["source"] = json!(source);
    let detection = detect_source_identity_for(config["source"].as_str().unwrap_or(""), cameras);
    apply_source_identity(&config, &detection)
}

pub fn assign_destination(mut config: Value, field: &str, path: &str) -> Value {
    if matches!(field, "root" | "root2") {
        config[field] = json!(normalize_destination_path(path));
    }
    config
}

/// Pure core of `NativeApp::location_role`: which config role (if any)
/// currently points at this volume. `project_path` MUST be the volume's
/// COMMITTED effective path (its natural path, or a previously-committed
/// override) — never a value still being live-edited. Feeding it a mid-edit
/// buffer breaks role detection the moment the operator starts typing (the
/// v3.5 path editor's discriminating bug: an already-assigned destination
/// silently stops matching, so its edit never reaches config).
pub fn location_role_pure(config: &Value, path: &str, project_path: &str) -> Option<&'static str> {
    let text = |key: &str| config.get(key).and_then(Value::as_str).unwrap_or("");
    if text("source") == path {
        Some("source")
    } else if text("root") == project_path {
        Some("root")
    } else if text("root2") == project_path {
        Some("root2")
    } else {
        None
    }
}

/// Spatial role used by the disk-assignment board. The persisted workflow
/// contract remains the existing `source`/`root`/`root2` strings; this enum is
/// deliberately a UI model, not a second configuration source of truth.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DiskRole {
    Source,
    Primary,
    Backup,
}

impl DiskRole {
    pub fn field(self) -> &'static str {
        match self {
            Self::Source => "source",
            Self::Primary => "root",
            Self::Backup => "root2",
        }
    }

    fn from_field(field: &str) -> Option<Self> {
        match field {
            "source" => Some(Self::Source),
            "root" => Some(Self::Primary),
            "root2" => Some(Self::Backup),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DiskCardState {
    pub name: String,
    pub path: String,
    pub project_path: String,
    pub stable_id: Option<String>,
    pub free_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
    pub role: Option<DiskRole>,
    pub connected: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AssignmentConflict {
    Disconnected,
    MissingPhysicalIdentity,
    SamePhysicalDevice {
        occupied_by: DiskRole,
    },
    InsufficientSpace {
        required_bytes: u64,
        free_bytes: u64,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct AssignmentSlotState {
    pub role: DiskRole,
    pub required: bool,
    pub card: Option<DiskCardState>,
    pub conflict: Option<AssignmentConflict>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DiskAssignmentBoardModel {
    pub source: AssignmentSlotState,
    pub primary: AssignmentSlotState,
    pub backup: AssignmentSlotState,
    pub unassigned: Vec<DiskCardState>,
}

impl DiskAssignmentBoardModel {
    pub fn slot(&self, role: DiskRole) -> &AssignmentSlotState {
        match role {
            DiskRole::Source => &self.source,
            DiskRole::Primary => &self.primary,
            DiskRole::Backup => &self.backup,
        }
    }

    fn assigned_cards(&self) -> impl Iterator<Item = &DiskCardState> {
        [
            self.source.card.as_ref(),
            self.primary.card.as_ref(),
            self.backup.card.as_ref(),
        ]
        .into_iter()
        .flatten()
    }

    pub fn is_ready(&self) -> bool {
        [&self.source, &self.primary, &self.backup]
            .into_iter()
            .all(|slot| match &slot.card {
                Some(card) => card.connected && slot.conflict.is_none(),
                None => !slot.required,
            })
    }
}

fn disk_card_from_location(
    config: &Value,
    location: &Value,
    path_overrides: &std::collections::HashMap<String, String>,
) -> DiskCardState {
    let path = location
        .get("path")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let natural_project_path = location
        .get("project_path")
        .and_then(Value::as_str)
        .unwrap_or(&path);
    let project_path = effective_destination_path(
        natural_project_path,
        path_overrides.get(&path).map(String::as_str),
    );
    let role = location_role_pure(config, &path, &project_path).and_then(DiskRole::from_field);
    DiskCardState {
        name: location
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(&path)
            .to_string(),
        path,
        project_path,
        stable_id: location
            .get("stable_id")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .map(ToOwned::to_owned),
        free_bytes: location.get("free_bytes").and_then(Value::as_u64),
        total_bytes: location.get("total_bytes").and_then(Value::as_u64),
        role,
        connected: true,
    }
}

fn missing_disk(role: DiskRole, path: &str) -> DiskCardState {
    let name = std::path::Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or(path)
        .to_string();
    DiskCardState {
        name,
        path: path.to_string(),
        project_path: path.to_string(),
        stable_id: None,
        free_bytes: None,
        total_bytes: None,
        role: Some(role),
        connected: false,
    }
}

fn slot_state(role: DiskRole, required: bool, card: Option<DiskCardState>) -> AssignmentSlotState {
    let conflict = card.as_ref().and_then(|card| {
        if !card.connected {
            Some(AssignmentConflict::Disconnected)
        } else if card.stable_id.is_none() {
            Some(AssignmentConflict::MissingPhysicalIdentity)
        } else {
            None
        }
    });
    AssignmentSlotState {
        role,
        required,
        card,
        conflict,
    }
}

fn mark_same_physical_conflict(left: &mut AssignmentSlotState, right: &mut AssignmentSlotState) {
    let same = left
        .card
        .as_ref()
        .and_then(|card| card.stable_id.as_deref())
        .zip(
            right
                .card
                .as_ref()
                .and_then(|card| card.stable_id.as_deref()),
        )
        .is_some_and(|(left_id, right_id)| !left_id.trim().is_empty() && left_id == right_id);
    if same {
        left.conflict = Some(AssignmentConflict::SamePhysicalDevice {
            occupied_by: right.role,
        });
        right.conflict = Some(AssignmentConflict::SamePhysicalDevice {
            occupied_by: left.role,
        });
    }
}

/// Build the entire disk board from the current config plus mounted-location
/// snapshot. Destination-path overrides are committed UI state and therefore
/// participate in role resolution; live text-edit buffers deliberately do not.
pub fn disk_assignment_board_model(
    config: &Value,
    locations: &[Value],
    path_overrides: &std::collections::HashMap<String, String>,
) -> DiskAssignmentBoardModel {
    let mut source = None;
    let mut primary = None;
    let mut backup = None;
    let mut unassigned = Vec::new();
    for location in locations {
        let card = disk_card_from_location(config, location, path_overrides);
        match card.role {
            Some(DiskRole::Source) if source.is_none() => source = Some(card),
            Some(DiskRole::Primary) if primary.is_none() => primary = Some(card),
            Some(DiskRole::Backup) if backup.is_none() => backup = Some(card),
            _ => unassigned.push(card),
        }
    }

    let configured = |role: DiskRole| {
        config
            .get(role.field())
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
    };
    if source.is_none() && !configured(DiskRole::Source).is_empty() {
        source = Some(missing_disk(DiskRole::Source, configured(DiskRole::Source)));
    }
    if primary.is_none() && !configured(DiskRole::Primary).is_empty() {
        primary = Some(missing_disk(
            DiskRole::Primary,
            configured(DiskRole::Primary),
        ));
    }
    if backup.is_none() && !configured(DiskRole::Backup).is_empty() {
        backup = Some(missing_disk(DiskRole::Backup, configured(DiskRole::Backup)));
    }

    let mut board = DiskAssignmentBoardModel {
        source: slot_state(DiskRole::Source, true, source),
        primary: slot_state(DiskRole::Primary, true, primary),
        // A second physical destination strengthens the copy, but it is not
        // required to begin an ingest. If one is assigned, `is_ready` still
        // requires it to be connected and conflict-free.
        backup: slot_state(DiskRole::Backup, false, backup),
        unassigned,
    };
    mark_same_physical_conflict(&mut board.source, &mut board.primary);
    mark_same_physical_conflict(&mut board.source, &mut board.backup);
    mark_same_physical_conflict(&mut board.primary, &mut board.backup);
    board
}

/// Preflight a candidate before the UI commits it to a role. A card may move
/// between roles, but a second path on the same physical filesystem is never
/// presented as an independent copy. Capacity applies to destinations only.
pub fn assignment_conflict(
    board: &DiskAssignmentBoardModel,
    candidate: &DiskCardState,
    target: DiskRole,
    required_bytes: Option<u64>,
) -> Option<AssignmentConflict> {
    if let Some(candidate_id) = candidate
        .stable_id
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        for assigned in board.assigned_cards() {
            let Some(occupied_by) = assigned.role else {
                continue;
            };
            if candidate.role == Some(occupied_by) || occupied_by == target {
                continue;
            }
            if assigned.stable_id.as_deref() == Some(candidate_id) {
                return Some(AssignmentConflict::SamePhysicalDevice { occupied_by });
            }
        }
    }

    if target != DiskRole::Source {
        if let (Some(required_bytes), Some(free_bytes)) = (required_bytes, candidate.free_bytes) {
            if required_bytes > free_bytes {
                return Some(AssignmentConflict::InsufficientSpace {
                    required_bytes,
                    free_bytes,
                });
            }
        }
    }
    None
}

/// v3.5 per-volume path editor: the override wins over the volume's natural
/// (auto-detected) project path, but only when non-blank — "si no hay
/// override, se usa la ruta natural del volumen montado" (design v3 README).
pub fn effective_destination_path(
    natural_project_path: &str,
    override_value: Option<&str>,
) -> String {
    match override_value {
        Some(value) if !value.trim().is_empty() => value.to_string(),
        _ => natural_project_path.to_string(),
    }
}

/// What committing an edited/picked destination path for a volume should do:
/// normalize it through the exact same `normalize_destination_path` pipeline
/// as every other destination write in the app (role button, the retired
/// "Asignar manualmente"), and — only when the volume already holds a
/// destination role (Primario/Backup) — say which config field to re-push it
/// into. Fuente is a read role, not a destination: it must never be
/// repointed by this field, since source identity detection needs the true
/// card root, not an arbitrary subfolder. A blank `typed_value` (the field
/// cleared) reverts to the natural project path instead of normalizing an
/// empty string.
pub fn resolve_path_commit(
    current_role: Option<&str>,
    natural_project_path: &str,
    typed_value: &str,
) -> (String, Option<(&'static str, String)>) {
    let resolved = if typed_value.trim().is_empty() {
        natural_project_path.to_string()
    } else {
        normalize_destination_path(typed_value)
    };
    let push = match current_role {
        Some("root") => Some(("root", resolved.clone())),
        Some("root2") => Some(("root2", resolved.clone())),
        _ => None,
    };
    (resolved, push)
}

/// Accesos Rápidos: a real history of used paths, not a favorites list —
/// most-recent-first, deduped, capped at `max` (design v3 README §Columna 1).
pub fn push_path_history(mut history: Vec<String>, path: &str, max: usize) -> Vec<String> {
    let path = path.trim();
    if path.is_empty() {
        return history;
    }
    history.retain(|existing| existing != path);
    history.insert(0, path.to_string());
    history.truncate(max);
    history
}

pub fn apply_preset_id(config: Value, preset_id: &str) -> Value {
    apply_preset(config, Some(preset_id))
}

/// Cameras to offer in the ingest picker: the project roster, in order, with the
/// currently-active camera appended if it is not already in the roster. Blank and
/// duplicate roster entries are dropped. Appending the active value means a camera
/// set by a preset (e.g. `SOUND`) or a stale hand-set value is never silently
/// hidden — the picker always shows the camera the next ingest would actually use.
pub fn camera_choices(roster: &[String], active: &str) -> Vec<String> {
    let mut choices: Vec<String> = Vec::new();
    for camera in roster {
        let camera = camera.trim();
        if !camera.is_empty() && !choices.iter().any(|c| c == camera) {
            choices.push(camera.to_string());
        }
    }
    let active = active.trim();
    if !active.is_empty() && !choices.iter().any(|c| c == active) {
        choices.push(active.to_string());
    }
    choices
}

pub fn locations_signature(locations: &[Value]) -> String {
    locations
        .iter()
        .map(|loc| {
            format!(
                "{}|{}|{}|{}",
                loc.get("name").and_then(Value::as_str).unwrap_or(""),
                loc.get("path").and_then(Value::as_str).unwrap_or(""),
                loc.get("project_path")
                    .and_then(Value::as_str)
                    .unwrap_or(""),
                loc.get("stable_id").and_then(Value::as_str).unwrap_or("")
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Editable string mirror of a `Project` for the GUI wizard. Edits are
/// kept as text and validated on `to_project`; only `load`/`save` touch disk, so
/// the form survives repaints and a typo never writes a broken profile.
#[derive(Clone, Debug)]
pub struct ProjectForm {
    pub name: String,
    pub slug: String,
    /// Comma/newline-separated camera roster.
    pub cameras: String,
    pub ascmhl_author: String,
    pub production_dir: String,
    pub dailies_dir: String,
    pub reports_dir: String,
    pub camera_media_dir: String,
    pub sound_media_dir: String,
    pub roll_camera_infix: String,
    pub roll_sound_prefix: String,
    pub roll_digits: String,
    pub expected_width: String,
    pub expected_height: String,
    /// Empty = no fps assertion (`None`).
    pub expected_fps: String,
    /// Preserved verbatim while the GUI does not expose color-pipeline editing.
    pub color: crate::project::ColorSpec,
    /// `.cube` 3D LUT path, or empty for no look.
    pub dailies_lut: String,
    pub dailies_burn_timecode: bool,
    pub dailies_burn_clipname: bool,
    /// Preserved verbatim — the wizard edits the LUT/burn-in look, not the
    /// ladder itself (no ladder editor UI in this phase).
    pub dailies_ladder: Vec<crate::project::ProxyRung>,
}

impl ProjectForm {
    pub fn from_project(p: &crate::project::Project) -> Self {
        ProjectForm {
            name: p.name.clone(),
            slug: p.slug.clone(),
            cameras: p.cameras.join(", "),
            ascmhl_author: p.ascmhl_author.clone(),
            production_dir: p.layout.production_dir.clone(),
            dailies_dir: p.layout.dailies_dir.clone(),
            reports_dir: p.layout.reports_dir.clone(),
            camera_media_dir: p.layout.camera_media_dir.clone(),
            sound_media_dir: p.layout.sound_media_dir.clone(),
            roll_camera_infix: p.roll.camera_infix.clone(),
            roll_sound_prefix: p.roll.sound_prefix.clone(),
            roll_digits: p.roll.digits.to_string(),
            expected_width: p.qc.expected_width.to_string(),
            expected_height: p.qc.expected_height.to_string(),
            expected_fps: p
                .qc
                .expected_fps
                .map(|f| format!("{f}"))
                .unwrap_or_default(),
            color: p.color.clone(),
            dailies_lut: p.dailies.lut.clone().unwrap_or_default(),
            dailies_burn_timecode: p.dailies.burn_timecode,
            dailies_burn_clipname: p.dailies.burn_clipname,
            dailies_ladder: p.dailies.ladder.clone(),
        }
    }

    /// Validate the edited text into a `Project`, with Spanish errors. Blank dir
    /// fields fall back to the seed default so a path component is never empty.
    /// Parse the comma/newline-separated roster text into camera ids, trimming
    /// whitespace and dropping blanks. Same grammar `to_project` validates, so the
    /// ingest picker and the saved profile never disagree on the roster.
    pub fn camera_list(&self) -> Vec<String> {
        self.cameras
            .split([',', '\n'])
            .map(|c| c.trim().to_string())
            .filter(|c| !c.is_empty())
            .collect()
    }

    pub fn to_project(&self) -> Result<crate::project::Project, String> {
        use crate::project::{LayoutSpec, Project, QcSpec, RollGrammar};

        let cameras: Vec<String> = self.camera_list();
        if cameras.is_empty() {
            return Err("Define al menos una camara en el roster del proyecto".into());
        }
        if self.slug.trim().is_empty() {
            return Err("El slug del proyecto no puede estar vacio".into());
        }
        let digits: usize = self
            .roll_digits
            .trim()
            .parse()
            .map_err(|_| format!("Digitos de roll invalidos: '{}'", self.roll_digits))?;
        if digits == 0 || digits > 8 {
            return Err("Los digitos de roll deben estar entre 1 y 8".into());
        }
        let parse_dim = |s: &str, label: &str| -> Result<i64, String> {
            let s = s.trim();
            if s.is_empty() {
                return Ok(0);
            }
            s.parse().map_err(|_| format!("{label} invalido: '{s}'"))
        };
        let expected_width = parse_dim(&self.expected_width, "Ancho QC")?;
        let expected_height = parse_dim(&self.expected_height, "Alto QC")?;
        let expected_fps = {
            let s = self.expected_fps.trim();
            if s.is_empty() {
                None
            } else {
                Some(
                    s.parse::<f64>()
                        .map_err(|_| format!("FPS QC invalido: '{s}'"))?,
                )
            }
        };
        let seed = LayoutSpec::default();
        let dir_or = |s: &str, d: &str| {
            let t = s.trim();
            if t.is_empty() {
                d.to_string()
            } else {
                t.to_string()
            }
        };
        Ok(Project {
            name: self.name.trim().to_string(),
            slug: self.slug.trim().to_string(),
            cameras,
            layout: LayoutSpec {
                production_dir: dir_or(&self.production_dir, &seed.production_dir),
                dailies_dir: dir_or(&self.dailies_dir, &seed.dailies_dir),
                reports_dir: dir_or(&self.reports_dir, &seed.reports_dir),
                camera_media_dir: dir_or(&self.camera_media_dir, &seed.camera_media_dir),
                sound_media_dir: dir_or(&self.sound_media_dir, &seed.sound_media_dir),
            },
            ascmhl_author: self.ascmhl_author.trim().to_string(),
            qc: QcSpec {
                expected_width,
                expected_height,
                expected_fps,
            },
            roll: RollGrammar {
                camera_infix: self.roll_camera_infix.clone(),
                sound_prefix: self.roll_sound_prefix.clone(),
                digits,
            },
            color: self.color.clone(),
            dailies: crate::project::DailiesSpec {
                lut: {
                    let t = self.dailies_lut.trim();
                    if t.is_empty() {
                        None
                    } else {
                        Some(t.to_string())
                    }
                },
                burn_timecode: self.dailies_burn_timecode,
                burn_clipname: self.dailies_burn_clipname,
                ladder: self.dailies_ladder.clone(),
            },
        })
    }

    /// Load the active profile into the form (the seed default if none exists).
    pub fn load() -> Self {
        Self::from_project(&crate::project::Project::load(
            &crate::project::project_path(),
        ))
    }

    /// Validate and persist to `project_path()`.
    pub fn save(&self) -> Result<(), String> {
        self.to_project()?
            .save(&crate::project::project_path())
            .map_err(|e| e.to_string())
    }
}

/// a non-empty serial queue guards the close exactly like a running
/// job — quitting would silently drop intakes the operator explicitly queued.
pub fn close_policy(job_running: bool, queued: bool, confirm_close: impl FnOnce() -> bool) -> bool {
    !(job_running || queued) || confirm_close()
}

pub fn ingest_policy(confirm_ingest: impl FnOnce() -> bool) -> bool {
    confirm_ingest()
}

/// Apple production-readiness audit (2026-07-06), P1.7: whether a finished
/// job may mark the copy verified — the boolean that (with a backup root
/// set) unlocks "Liberar tarjeta". `ReleaseCheck` is informational-only by
/// design (AGENTS.md: "release-check NUNCA firma el gate") and exits 0 even
/// with an UNFILLED Card Release Gate checklist (an unfilled item is an
/// "aviso", not a "falta" — see `release_check::release_check_findings`).
/// Only a job that read THIS card and matched it with its copies may unlock
/// release. The command it ran says so: an ingest without `--copy-plan-b`
/// copies nothing, and a full verification without `--source` only proves that
/// the discs are intact, not that the card is on them.
pub fn job_marks_copy_verified(action: Option<NativeAction>, status: &str, cmd: &[String]) -> bool {
    let proof = match action {
        Some(NativeAction::Ingest) => "--copy-plan-b",
        Some(NativeAction::ReleaseVerify) => "--source",
        _ => return false,
    };
    status == "finished" && cmd.iter().any(|arg| arg == proof)
}

/// Auditoría B05 (2026-07-09): huella de la IDENTIDAD de la ingesta en el
/// momento en que se verificó la copia. `copy_verified` era un bool desnudo:
/// tras verificar la tarjeta A, cambiar cámara/roll/jornada/preset — o
/// intercambiar físicamente la tarjeta en la misma ruta — dejaba el gate
/// "Liberar tarjeta" en verde para una ingesta DISTINTA de la verificada
/// (autorización operacional falsa: el operador formatea la tarjeta B).
/// El gate compara la huella de cuando se verificó contra la actual; toda
/// mutación de identidad lo invalida en un solo sitio, en vez de esparcir
/// resets por cada campo (el patrón que ya dejó escapar estos vectores).
/// Pura sobre `config` para que el test no necesite montar la GUI.
pub fn ingest_identity(config: &Value) -> String {
    const IDENTITY_KEYS: [&str; 10] = [
        "source",
        "root",
        "root2",
        "camera",
        "roll",
        "date",
        "episode_block",
        "day",
        "unit",
        "media_kind",
    ];
    IDENTITY_KEYS
        .iter()
        .map(|key| {
            config
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string()
        })
        .collect::<Vec<_>>()
        .join("\u{1f}")
}

/// Stable physical-storage identity used by the Card Release Gate.  The
/// display name is deliberately absent: labels and mount paths can be reused
/// after a card swap and therefore are not evidence of physical identity.
#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct VolumeIdentity {
    pub stable_id: String,
    pub mount_path: String,
}

/// Complete identity frozen when a verifying job is launched.  The editable
/// workflow fields and the required source/primary filesystems must still
/// match when the job settles and when release is requested.  A backup is
/// included in the identity only when one is assigned.
#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct GateIdentity {
    pub workflow_identity: String,
    pub source_volume: VolumeIdentity,
    pub primary_volume: VolumeIdentity,
    pub backup_volume: Option<VolumeIdentity>,
}

/// Pure seam for physical-volume lookup.  Tests supply deterministic
/// identities; production uses the platform-native resolver in server::paths.
pub trait VolumeIdentityResolver {
    fn resolve(&self, path: &std::path::Path) -> Result<VolumeIdentity, String>;
}

pub fn destinations_are_physically_distinct(
    primary: &VolumeIdentity,
    backup: &VolumeIdentity,
) -> bool {
    !primary.stable_id.trim().is_empty()
        && !backup.stable_id.trim().is_empty()
        && primary.stable_id != backup.stable_id
}

/// Resolve the current release identity. Missing required paths, missing
/// native IDs, or two assigned destination folders on one filesystem are all
/// fail-closed errors. An unassigned backup is not an identity error.
pub fn gate_identity(
    config: &Value,
    volumes: &dyn VolumeIdentityResolver,
) -> Result<GateIdentity, String> {
    let required_path = |key: &str| -> Result<std::path::PathBuf, String> {
        let raw = config.get(key).and_then(Value::as_str).unwrap_or("").trim();
        if raw.is_empty() {
            return Err(format!("missing {key} path for physical identity"));
        }
        let value = if key == "root" {
            normalize_destination_path(raw)
        } else {
            raw.to_string()
        };
        Ok(std::path::PathBuf::from(value))
    };

    let source_volume = volumes.resolve(&required_path("source")?)?;
    let primary_volume = volumes.resolve(&required_path("root")?)?;
    let raw_backup = config
        .get("root2")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let backup_volume = if raw_backup.is_empty() {
        None
    } else {
        let path = std::path::PathBuf::from(normalize_destination_path(raw_backup));
        let backup = volumes.resolve(&path)?;
        if !destinations_are_physically_distinct(&primary_volume, &backup) {
            return Err("primary and backup resolve to the same physical volume".to_string());
        }
        Some(backup)
    };
    Ok(GateIdentity {
        workflow_identity: ingest_identity(config),
        source_volume,
        primary_volume,
        backup_volume,
    })
}

/// Completion/release comparison helper. Resolution errors never preserve a
/// previous proof: native identity is security evidence, not optional UI data.
pub fn gate_identity_matches(
    launched: Option<&GateIdentity>,
    current: Result<&GateIdentity, &str>,
) -> bool {
    matches!((launched, current), (Some(launch), Ok(now)) if launch == now)
}

/// Apple production-readiness audit (2026-07-06), P1.7 (deeper half): does
/// the Card Release Gate checklist itself allow release? `faltas` (blocking)
/// must be empty — same bar `workflow ReleaseCheck` already exits non-zero
/// on. `avisos` must ALSO be empty: today the only aviso `release_check`
/// emits is an unfilled checklist item (hand-edited by the DIT in
/// `workflow_log.md`, no in-app UI fills it) — so treating it as a
/// non-blocking warning let the gate open with zero human sign-off. Pure
/// over already-computed findings so the caller can cache them (this must
/// not re-walk the roll tree on every egui frame).
pub fn release_gate_clear(faltas: &[String], avisos: &[String]) -> bool {
    faltas.is_empty() && avisos.is_empty()
}
