//! NativeApp: the app state struct and its pure derivations (status,
//! progress, readiness, config accessors, session reset). No job
//! orchestration and no panel layout lives here.

#![cfg_attr(test, allow(dead_code))]

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StatusTone {
    Idle,
    Running,
    Ok,
    Warn,
    Fail,
}

/// How the last ingest ended, when it did not end well. Kept apart from
/// `status` because any later message replaces that text, and a card that was
/// not copied must not look ready again because someone moved a switch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum IngestOutcome {
    /// What the engine said, and what to do about it when we know.
    Failed {
        reason: Option<String>,
        hint: Option<&'static str>,
    },
    Stopped,
}

/// Only the paths frozen by the runner belong next to its measured progress.
pub(crate) struct IntakeRoute {
    pub source: String,
    pub destinations: Vec<String>,
}

impl IntakeRoute {
    pub fn from_config(config: &Value) -> Self {
        Self {
            source: config["source"].as_str().unwrap_or_default().into(),
            destinations: ["root", "root2"]
                .iter()
                .filter_map(|key| config[*key].as_str())
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned)
                .collect(),
        }
    }
}

pub(crate) struct NativeApp {
    pub(crate) config: Value,
    pub(crate) presets: Vec<Value>,
    pub(crate) locations: Vec<Value>,
    pub(crate) location_signature: String,
    pub(crate) last_location_refresh: Instant,
    pub(crate) current_job_id: Option<String>,
    /// Real measured progress of the running job, parsed from the
    /// engine's `PROGRESO` lines; `None` before the first line arrives or when
    /// no job is running.
    pub(crate) current_progress: Option<Progress>,
    pub(crate) active_route: Option<IntakeRoute>,
    pub(crate) last_job_poll: Instant,
    /// Written only by `set_status`, always with its tone. The tone is never
    /// read back from the words: they change with the language.
    pub(crate) status: String,
    pub(crate) tone: StatusTone,
    pub(crate) ingest_outcome: Option<IngestOutcome>,
    /// Source of an ingest that failed while another one was waiting in the
    /// queue. Stays on screen until the operator dismisses it.
    pub(crate) failed_before: Option<String>,
    pub(crate) failed_source: Option<String>,
    /// The operator asked to see the log; cleared once it has been scrolled to.
    pub(crate) reveal_log: bool,
    /// Open state of the three central folds (rediseño 2026-12): plan de
    /// copia, acciones y registro.
    pub(crate) fold_plan_open: bool,
    pub(crate) fold_actions_open: bool,
    pub(crate) fold_log_open: bool,
    /// Ventana estrecha: la Jornada abre como superposición desde la
    /// cabecera (el panel derecho solo vive con ≥1200×750).
    pub(crate) jornada_overlay: bool,
    pub(crate) log: String,
    pub(crate) released: bool,
    pub(crate) copy_verified: bool,
    /// B05: identidad editable + física capturada al verificarse la copia;
    /// `release_verified()` exige que siga coincidiendo con config y media.
    pub(crate) verified_identity: Option<GateIdentity>,
    /// When the last ingest was verified, for the ingest button's green moment.
    pub(crate) verified_at: Option<Instant>,
    /// A stopped or failed ingest waiting for Keep or Undo.
    pub(crate) pending_undo: Option<super::stop::PendingUndo>,
    /// Wave 3: identidad completa capturada al LANZAR el job (no al
    /// completarlo). Si cambia un campo o volumen físico entre lanzamiento y
    /// completitud, el éxito del job A NO se acredita a la config/media B.
    /// `None` = no hay job de ingesta en curso o el último no era ingesta.
    pub(crate) launch_identity: Option<GateIdentity>,
    pub(crate) auto_refresh: bool,
    pub(crate) project_form: ProjectForm,
    pub(crate) current_job_action: Option<NativeAction>,
    pub(crate) current_plan: Option<Plan>,
    pub(crate) plan_used: bool,
    pub(crate) project_open: bool,
    pub(crate) project_advanced_open: bool,
    /// Memoria de tamaño de ventana (spec 0004 req. 9): último tamaño
    /// confirmado en disco y el pendiente de estabilizar (un arrastre de
    /// borde escribe al parar, no en cada frame).
    pub(crate) window_remembered: Option<[f32; 2]>,
    pub(crate) window_pending: Option<[f32; 2]>,
    pub(crate) window_pending_at: Instant,
    /// Volumes the operator retired from the list with ⏏ (UI-only; never
    /// unmounts). Restored via the "Mostrar N ocultos" link.
    #[cfg(test)]
    pub(crate) ejected: std::collections::HashSet<String>,
    /// "Guardar como preset…" name prompt; Some = the input row is open.
    pub(crate) preset_prompt: Option<String>,
    /// rows currently shown/edited in the "Revisión de clips"
    /// panel, cached so they're not reloaded from disk every frame.
    pub(crate) review_rows: Vec<crate::gui_model::ReviewClipRow>,
    /// Cache key (shootday|camera|roll) `review_rows` was loaded for — a
    /// change means the resolved roll moved on and rows must reload.
    pub(crate) review_rows_key: String,
    /// Apple production-readiness audit (2026-07-06), P1.7: whether the Card
    /// Release Gate checklist (`workflow_log.md`, hand-filled by the DIT —
    /// no in-app UI writes it) is currently clean (zero faltas, zero
    /// unfilled items). Fail-safe default `false`: a fresh session shows
    /// "blocked" until the first periodic check proves otherwise, never the
    /// other way round. Cached — `release_check_findings` walks the roll
    /// tree and reads files, so this must never run on every egui frame.
    pub(crate) release_gate_clear: bool,
    /// v3.5: per-volume destination-path overrides, keyed by the volume's
    /// raw mount `path` (row 2 of `volume_card`). Deliberately EPHEMERAL —
    /// never persisted to config.json. Cards get ejected/reinserted (often
    /// a *different* physical card mounting at the same `/Volumes/...`
    /// path) constantly in a DIT workflow; a saved override surviving a
    /// restart would silently apply to whatever mounts next. `path_history`
    /// (the "Accesos Rápidos" list) is the part meant to survive a restart,
    /// and it lives in `config["path_history"]` instead — see
    /// `path_history()`/`remember_path_used`.
    pub(crate) path_overrides: std::collections::HashMap<String, String>,
    /// Live TextEdit scratch buffer for row 2, one entry per volume —
    /// deliberately SEPARATE from `path_overrides`. Binding the widget
    /// directly to `path_overrides` was the v3.5 bug: role detection
    /// (`location_role`/`effective_dest_path`) must always see the
    /// COMMITTED value, never a value still being typed, or an
    /// already-assigned destination's edit silently never reaches config
    /// (see `commit_path_override`).
    pub(crate) path_edit_buffer: std::collections::HashMap<String, String>,
    /// Which volume's path field last had focus — "Accesos Rápidos" applies
    /// a clicked entry here (design v3 README: "el último campo de ruta que
    /// el usuario tocó").
    pub(crate) last_focused_vol: Option<String>,
    /// Ephemeral direct-manipulation state for the spatial disk board. Paths
    /// identify the current mounted snapshot; topology refresh prunes both so
    /// a replacement card at the same display label never inherits selection.
    pub(crate) selected_disk_path: Option<String>,
    pub(crate) dragged_disk_path: Option<String>,
}

impl NativeApp {
    pub(crate) fn current_gate_identity(&self) -> Result<GateIdentity, String> {
        crate::gui_model::gate_identity(&self.config, &NativeVolumeIdentityResolver)
    }

    pub(crate) fn new() -> Self {
        let config = load_config();
        let locations = list_storage_locations(&config);
        let location_signature = locations_signature(&locations);
        // P1.6: surface a partial bookmark-restore failure at launch instead
        // of silently dropping it (the old bare `restore_access()` count was
        // discarded entirely) — only macOS/sandboxed builds ever have
        // bookmarks to restore, so this is empty everywhere else.
        let (_bookmarks_restored, bookmarks_failed) = bookmarks::restore_access();
        let log = if bookmarks_failed > 0 {
            trf(
                "bookmark.restore_partial_failure",
                &[("count", &bookmarks_failed.to_string())],
            )
        } else {
            String::new()
        };
        Self {
            config,
            presets: presets().as_array().cloned().unwrap_or_default(),
            locations,
            location_signature,
            last_location_refresh: Instant::now() - LOCATION_REFRESH_INTERVAL,
            current_job_id: None,
            current_progress: None,
            active_route: None,
            last_job_poll: Instant::now() - JOB_POLL_INTERVAL,
            status: String::new(),
            tone: StatusTone::Idle,
            ingest_outcome: None,
            failed_before: None,
            failed_source: None,
            reveal_log: false,
            fold_plan_open: false,
            fold_actions_open: false,
            fold_log_open: false,
            jornada_overlay: false,
            log,
            released: false,
            copy_verified: false,
            verified_identity: None,
            verified_at: None,
            pending_undo: None,
            launch_identity: None,
            auto_refresh: true,
            project_form: ProjectForm::load(),
            current_job_action: None,
            current_plan: None,
            plan_used: false,
            project_open: false,
            project_advanced_open: false,
            #[cfg(test)]
            ejected: std::collections::HashSet::new(),
            preset_prompt: None,
            review_rows: Vec::new(),
            review_rows_key: String::new(),
            release_gate_clear: false,
            window_remembered: None,
            window_pending: None,
            window_pending_at: Instant::now(),
            path_overrides: std::collections::HashMap::new(),
            path_edit_buffer: std::collections::HashMap::new(),
            last_focused_vol: None,
            selected_disk_path: None,
            dragged_disk_path: None,
        }
    }

    /// Human label for a queued/running intake in the "En cola" list:
    /// "CARD_A015 → B_CAM" (source volume name → camera).
    pub(crate) fn ingest_queue_label(&self) -> String {
        let source_name = std::path::Path::new(&self.text_value("source"))
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| tr("label.card_fallback").to_string());
        format!("{source_name} → {}", self.text_value("camera"))
    }

    /// Chip label = the REAL preset name, compacted: the part after the last
    /// "·" separator (a "Proyecto · Dron" name shows just "Dron"). The old index-mapped
    /// design labels lied about what a chip applied.
    pub(crate) fn preset_label(&self, preset: &Value) -> String {
        let name = preset
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("Preset");
        name.rsplit('·')
            .next()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(name)
            .to_string()
    }

    pub(crate) fn text_value(&self, key: &str) -> String {
        self.config
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    }

    pub(crate) fn bool_value(&self, key: &str) -> bool {
        self.config
            .get(key)
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    pub(crate) fn set_bool_value(&mut self, key: &str, value: bool) {
        let changed = self.bool_value(key) != value;
        self.config[key] = json!(value);
        if changed {
            self.save_current_config();
            if matches!(key, "copy_plan_b") {
                self.maybe_invalidate_plan();
            }
        }
    }

    /// Set a text field and, if it changed, persist + (for identity fields)
    /// invalidate a stale plan. Shared by every Jornada text/segmented field.
    pub(crate) fn set_text_field(&mut self, key: &str, value: String, affects_plan: bool) {
        if self.text_value(key) == value {
            return;
        }
        self.config[key] = json!(value);
        self.save_current_config();
        if affects_plan {
            self.maybe_invalidate_plan();
        }
    }

    pub(crate) fn maybe_invalidate_plan(&mut self) {
        if let Some(plan) = &self.current_plan {
            if plan.is_stale(&self.config) {
                self.clear_plan();
            }
        }
    }

    pub(crate) fn clear_plan(&mut self) {
        self.current_plan = None;
        self.set_status(StatusTone::Idle, tr("status.plan_stale"));
    }

    pub(crate) fn clear_duplicate_roles(&mut self, assigned_field: &str) {
        let assigned = self.text_value(assigned_field);
        if assigned.trim().is_empty() {
            return;
        }
        let assigned_project = normalize_destination_path(&assigned);
        for field in ["source", "root", "root2"] {
            if field == assigned_field {
                continue;
            }
            let value = self.text_value(field);
            if value.trim().is_empty() {
                continue;
            }
            let value_project = normalize_destination_path(&value);
            if value == assigned
                || (!assigned_project.is_empty() && assigned_project == value_project)
            {
                self.config[field] = json!("");
                self.maybe_invalidate_plan();
            }
        }
    }

    pub(crate) fn route_ready(&self) -> bool {
        let source_ready = !self.text_value("source").trim().is_empty();
        let primary_ready = !self.text_value("root").trim().is_empty();
        source_ready && primary_ready
    }

    /// Readiness shown to the operator. The engine only needs configured
    /// source + primary paths, but the UI must not call that route "ready"
    /// until the assigned, connected media also have distinct physical
    /// identities. Backup remains optional; if assigned, the board validates
    /// it like every other role.
    pub(crate) fn physical_route_ready(&self) -> bool {
        self.route_ready()
            && disk_assignment_board_model(&self.config, &self.locations, &self.path_overrides)
                .is_ready()
    }

    pub(crate) fn any_role_assigned(&self) -> bool {
        !self.text_value("source").trim().is_empty()
            || !self.text_value("root").trim().is_empty()
            || !self.text_value("root2").trim().is_empty()
    }

    pub(crate) fn is_job_running(&self) -> bool {
        self.current_job_id.is_some() || crate::server::runner::any_job_running()
    }

    pub(crate) fn set_status(&mut self, tone: StatusTone, text: impl Into<String>) {
        self.tone = tone;
        self.status = text.into();
    }

    pub(crate) fn status_tone(&self) -> StatusTone {
        if self.released {
            return StatusTone::Ok;
        }
        if self.current_job_id.is_none() {
            match self.ingest_outcome {
                Some(IngestOutcome::Failed { .. }) => return StatusTone::Fail,
                Some(IngestOutcome::Stopped) => return StatusTone::Warn,
                None => {}
            }
        }
        self.tone
    }

    pub(crate) fn ingest_failed(&self) -> bool {
        matches!(self.ingest_outcome, Some(IngestOutcome::Failed { .. }))
    }

    /// The sentence under the ingest button when something needs attention:
    /// the failed or stopped ingest first, then the last warning or error.
    pub(crate) fn notice(&self) -> Option<(StatusTone, String)> {
        if self.current_job_id.is_some() || self.released {
            return None;
        }
        let attention = matches!(self.tone, StatusTone::Warn | StatusTone::Fail);
        match &self.ingest_outcome {
            Some(IngestOutcome::Failed { reason, hint }) => {
                let mut lines = Vec::new();
                lines.extend(reason.clone());
                lines.extend(hint.map(str::to_string));
                if lines.is_empty() {
                    lines.push(tr("progress.check_log_before_retry").to_string());
                }
                // What came after the failure: kept, undo refused, a conflict.
                if self.tone == StatusTone::Warn {
                    lines.push(self.status.clone());
                }
                Some((StatusTone::Fail, lines.join("\n")))
            }
            Some(IngestOutcome::Stopped) => {
                let mut text = tr("hero.ingest_stopped").to_string();
                if attention && self.status != tr("job.status_cancelled") {
                    text = format!("{text}\n{}", self.status);
                }
                Some((StatusTone::Warn, text))
            }
            None if attention => {
                let hint = panels::actionable_log_hint(&self.status).or_else(|| {
                    self.log
                        .lines()
                        .last()
                        .and_then(panels::actionable_log_hint)
                });
                let text = match hint {
                    Some(hint) => format!("{}\n{hint}", self.status),
                    None => self.status.clone(),
                };
                Some((self.tone, text))
            }
            None => None,
        }
    }

    /// How many disks the verified copy is on.
    #[cfg(test)]
    pub(crate) fn destination_count(&self) -> usize {
        ["root", "root2"]
            .iter()
            .filter(|key| !self.text_value(key).trim().is_empty())
            .count()
    }

    #[cfg(test)]
    pub(crate) fn verified_caption(&self) -> String {
        let copies = if self.destination_count() > 1 {
            tr("hero.verified_on_two")
        } else {
            tr("hero.verified_on_one")
        };
        // "auto" is a setting, not the name of a roll.
        let roll = self.text_value("roll");
        if roll.trim().is_empty() || roll.eq_ignore_ascii_case("auto") {
            copies.to_string()
        } else {
            format!("{roll} · {copies}")
        }
    }

    /// Whether the running job is an actual card COPY (Ingest) —
    /// the only jobs whose status may say "Copiando". Everything else
    /// (proxies, transcripts, checks…) presents by its own action label.
    pub(crate) fn job_is_copy(&self) -> bool {
        matches!(self.current_job_action, Some(NativeAction::Ingest))
    }

    /// Hero-button label while a background job blocks a new ingest: real
    /// copies keep "Copiando…"; anything else says so honestly (same
    /// mislabel class as `display_status`/`progress_label`, third call site).
    pub(crate) fn hero_job_label(&self) -> &'static str {
        if self.job_is_copy() {
            tr("hero.copying")
        } else {
            tr("hero.job_running")
        }
    }

    #[cfg(test)]
    pub(crate) fn display_status(&self) -> String {
        if self.released {
            tr("gate.released_status").to_string()
        } else if self.current_job_id.is_some() {
            if self.job_is_copy() {
                trf(
                    "status.copying_pct",
                    &[("pct", &self.progress_percent().to_string())],
                )
            } else {
                // Non-copy jobs use their own action label.
                let label = self
                    .current_job_action
                    .map(NativeAction::label)
                    // The only job without an action of its own is an undo.
                    .unwrap_or(tr("job.undo_label"));
                trf("status.job_running", &[("label", label)])
            }
        } else if self.release_verified() {
            tr("status.verified").to_string()
        } else if matches!(self.status_tone(), StatusTone::Fail) {
            tr("status.fail_short").to_string()
        } else if matches!(self.status_tone(), StatusTone::Warn) {
            // Full sentences go under the ingest button, where they fit.
            if self.ingest_outcome == Some(IngestOutcome::Stopped) {
                tr("job.status_cancelled").to_string()
            } else {
                tr("status.warn_short").to_string()
            }
        } else if self.physical_route_ready() {
            tr("status.route_ready").to_string()
        } else if self.any_role_assigned() {
            tr("status.route_incomplete").to_string()
        } else {
            tr("status.no_route").to_string()
        }
    }

    #[cfg(test)]
    pub(crate) fn display_status_color(&self) -> Color32 {
        if self.released {
            MUTED()
        } else if self.current_job_id.is_some() {
            ACCENT()
        } else {
            match self.status_tone() {
                StatusTone::Ok => {
                    if self.release_verified() {
                        OK()
                    } else if self.physical_route_ready() {
                        ACCENT()
                    } else if self.any_role_assigned() {
                        WARN()
                    } else {
                        MUTED()
                    }
                }
                StatusTone::Fail => FAIL(),
                StatusTone::Warn => WARN(),
                StatusTone::Running => ACCENT(),
                StatusTone::Idle => {
                    if self.physical_route_ready() {
                        ACCENT()
                    } else if self.any_role_assigned() {
                        WARN()
                    } else {
                        MUTED()
                    }
                }
            }
        }
    }

    /// The pill glows (a soft outer ring) on the two states that most need
    /// attention at a glance: an active copy, and a loud failure.
    #[cfg(test)]
    pub(crate) fn status_glow(&self) -> bool {
        self.current_job_id.is_some() || matches!(self.status_tone(), StatusTone::Fail)
    }

    pub(crate) fn progress_value(&self) -> f32 {
        if self.current_job_id.is_some() {
            self.current_progress
                .as_ref()
                .map_or(0.0, Progress::fraction)
        } else if self.released || self.release_verified() {
            1.0
        } else {
            0.0
        }
    }

    #[cfg(test)]
    pub(crate) fn progress_percent(&self) -> i32 {
        (self.progress_value() * 100.0).round() as i32
    }

    /// Job-card detail line mirroring the design's state machine captions.
    #[cfg(test)]
    pub(crate) fn progress_label(&self) -> &'static str {
        if self.released {
            tr("gate.released_status")
        } else if self.current_job_id.is_some() {
            if self.job_is_copy() {
                tr("progress.copying_verifying")
            } else {
                // See job_is_copy: a report must never claim
                // the card-copy caption.
                tr("progress.job_in_progress")
            }
        } else if self.release_verified() {
            if self.destination_count() > 1 {
                tr("progress.dual_destination_verified")
            } else {
                tr("progress.single_destination_verified")
            }
        } else if matches!(self.status_tone(), StatusTone::Fail) {
            tr("progress.check_log_before_retry")
        } else if self.route_ready() {
            tr("progress.awaiting_confirmation")
        } else {
            tr("progress.assign_source_and_primary")
        }
    }

    /// Whether the job card has anything to show this session (a job ran,
    /// is running, or the last one failed) — hidden on a fresh idle session.
    #[cfg(test)]
    pub(crate) fn job_card_visible(&self) -> bool {
        self.current_job_id.is_some()
            || self.copy_verified
            || self.released
            || matches!(self.status_tone(), StatusTone::Fail)
    }

    pub(crate) fn append_log_line(&mut self, line: &str) {
        if !self.log.trim().is_empty() {
            self.log.push('\n');
        }
        let timestamp = chrono::Local::now().format("%H:%M:%S");
        self.log.push_str(&format!("{timestamp}  {line}"));
    }

    pub(crate) fn reset_session_state(&mut self) {
        if self.is_job_running() {
            self.set_status(StatusTone::Warn, tr("status.reset_blocked_by_running_job"));
            return;
        }
        self.log.clear();
        self.released = false;
        self.copy_verified = false;
        self.verified_identity = None;
        self.launch_identity = None;
        self.current_job_action = None;
        self.ingest_outcome = None;
        self.failed_before = None;
        let text = if self.route_ready() {
            tr("status.route_ready")
        } else {
            tr("status.no_route")
        };
        self.set_status(StatusTone::Idle, text);
    }

    pub(crate) fn location_role(&self, path: &str, project_path: &str) -> Option<&'static str> {
        location_role_pure(&self.config, path, project_path)
    }

    /// The path shown/used for a volume's row-2 field: its override if one
    /// is set, else its natural (auto-detected) project path.
    pub(crate) fn effective_dest_path(&self, vol_path: &str, natural_project_path: &str) -> String {
        effective_destination_path(
            natural_project_path,
            self.path_overrides.get(vol_path).map(String::as_str),
        )
    }

    pub(crate) fn path_history(&self) -> Vec<String> {
        self.config
            .get("path_history")
            .and_then(Value::as_array)
            .map(|entries| {
                entries
                    .iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn remember_path_used(&mut self, path: &str) {
        let history = push_path_history(self.path_history(), path, MAX_PATH_HISTORY);
        self.config["path_history"] = json!(history);
        self.save_current_config();
    }

    /// Commits a typed/picked destination path for one volume: normalizes it
    /// (`resolve_path_commit`, same rule as every other destination write),
    /// stores it as that volume's override, and — only if the volume already
    /// holds Primario/Backup — re-pushes it into config immediately, since
    /// config isn't reactive to `path_overrides` and would otherwise point at
    /// the pre-edit path until the operator re-clicked the role segment.
    ///
    /// `previous_effective` is read from `path_overrides` — the COMMITTED
    /// map — never from `path_edit_buffer` (the live TextEdit scratch
    /// value). Reading the live buffer here was the v3.5 bug: it already
    /// holds the just-typed value by the time blur fires, so comparing it
    /// against `config["root"/"root2"]` (still the pre-edit value) always
    /// reports no role, and an already-assigned destination's edit never
    /// reaches config.
    pub(crate) fn commit_path_override(
        &mut self,
        vol_path: &str,
        natural_project_path: &str,
        typed_value: &str,
    ) {
        let previous_effective = self.effective_dest_path(vol_path, natural_project_path);
        // Focus->blur with no real edit (e.g. just clicking through the
        // field) must not touch config or add a no-op entry to Accesos
        // Rápidos — the design's history is paths the user *edits and
        // leaves*, not every blur.
        if typed_value.trim() == previous_effective.trim() {
            self.path_edit_buffer
                .insert(vol_path.to_string(), previous_effective);
            return;
        }
        let role = self.location_role(vol_path, &previous_effective);
        let (resolved, push) = resolve_path_commit(role, natural_project_path, typed_value);
        if resolved == natural_project_path && typed_value.trim().is_empty() {
            self.path_overrides.remove(vol_path);
        } else {
            self.path_overrides
                .insert(vol_path.to_string(), resolved.clone());
        }
        if let Some((field, value)) = push {
            self.assign_path(field, &value);
        }
        self.remember_path_used(&resolved);
        // Sync the live buffer to the resolved (possibly normalized or
        // reverted-to-natural) value so the field displays what's now
        // actually in effect instead of the raw, unnormalized typed text.
        self.path_edit_buffer.insert(vol_path.to_string(), resolved);
    }

    /// "Accesos Rápidos": applies a clicked history entry to whichever
    /// volume's path field last had focus (design v3 README: "el último
    /// campo de ruta que el usuario tocó") — a no-op if no volume has ever
    /// been focused this session.
    #[cfg(test)]
    pub(crate) fn apply_quick_access(&mut self, picked: &str) {
        let Some(vol_path) = self.last_focused_vol.clone() else {
            return;
        };
        let natural = self
            .locations
            .iter()
            .find(|loc| loc.get("path").and_then(Value::as_str) == Some(vol_path.as_str()))
            .and_then(|loc| loc.get("project_path").and_then(Value::as_str))
            .unwrap_or(&vol_path)
            .to_string();
        self.commit_path_override(&vol_path, &natural, picked);
    }

    /// A path override is only valid for the physical volume it was typed
    /// for. If a card is unplugged (or a different one mounts at the same
    /// path) the location signature changes — drop overrides/focus for
    /// volumes no longer present so a stale override never silently
    /// reapplies to whatever mounts next.
    pub(crate) fn prune_stale_path_state(&mut self) {
        let present: std::collections::HashSet<&str> = self
            .locations
            .iter()
            .filter_map(|loc| loc.get("path").and_then(Value::as_str))
            .collect();
        self.path_overrides
            .retain(|path, _| present.contains(path.as_str()));
        self.path_edit_buffer
            .retain(|path, _| present.contains(path.as_str()));
        if let Some(focused) = &self.last_focused_vol {
            if !present.contains(focused.as_str()) {
                self.last_focused_vol = None;
            }
        }
        if self
            .selected_disk_path
            .as_deref()
            .is_some_and(|path| !present.contains(path))
        {
            self.selected_disk_path = None;
        }
        if self
            .dragged_disk_path
            .as_deref()
            .is_some_and(|path| !present.contains(path))
        {
            self.dragged_disk_path = None;
        }
    }
}

// ─────────────────────────────────────────────────────────────────────
// Rediseño 2026-12 (spec 0004): titular de estado único. El estado vive
// como VALOR puro (`headline_state`), nunca se deduce del texto pintado:
// pintar sólo traduce claves y rellena argumentos.
// ─────────────────────────────────────────────────────────────────────

/// Icono del titular: mapea 1:1 con los SVG Bootstrap embebidos.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum HeadIcon {
    SdCard,
    Lock,
    Warning,
    ShieldCheck,
}

/// Tono semántico del titular: neutro (vacío), acento (listo/copiando), ok
/// (verificado/liberado), fail (fallido) y warn (detenido).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum HeadlineTone {
    Neutral,
    Accent,
    Ok,
    Warn,
    Fail,
}

/// Todo lo que el titular necesita para decidir. Valor puro y exhaustivo:
/// el orden de `headline_state` es el contrato de prioridades.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct HeadlineFacts {
    pub copying: bool,
    pub failed: bool,
    pub stopped: bool,
    pub verified: bool,
    pub released: bool,
    pub route_ready: bool,
    pub gate_clear: bool,
}

/// La forma del titular: icono, tono y CLAVES de texto. Las claves son el
/// contrato — cambiarlas obliga a tocar ES y EN a la vez
/// (`every_en_key_exists_in_es`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Headline {
    pub icon: HeadIcon,
    pub tone: HeadlineTone,
    pub title_key: &'static str,
    pub sub_key: &'static str,
}

/// Prioridades del titular único: un volcado en curso manda; después el
/// fallo y el detenido (que siguen en pantalla hasta dealt-with); después
/// liberado y verificado; después la ruta lista; al final, vacío.
pub(crate) fn headline_state(f: &HeadlineFacts) -> Headline {
    if f.copying {
        return Headline {
            icon: HeadIcon::Lock,
            tone: HeadlineTone::Accent,
            title_key: "hero.copy_title",
            sub_key: "hero.copy_sub",
        };
    }
    if f.failed {
        return Headline {
            icon: HeadIcon::Warning,
            tone: HeadlineTone::Fail,
            title_key: "hero.fail_title",
            sub_key: "hero.fail_sub",
        };
    }
    if f.stopped {
        return Headline {
            icon: HeadIcon::Warning,
            tone: HeadlineTone::Warn,
            title_key: "hero.stopped_title",
            sub_key: "hero.ingest_stopped",
        };
    }
    if f.released {
        return Headline {
            icon: HeadIcon::ShieldCheck,
            tone: HeadlineTone::Ok,
            title_key: "gate.released_status",
            sub_key: "hero.released_sub",
        };
    }
    if f.verified {
        return Headline {
            icon: HeadIcon::ShieldCheck,
            tone: HeadlineTone::Ok,
            title_key: "hero.verified_title",
            // El gate mande o no mande, el titular sigue diciendo lo que se
            // verificó; el subtítulo cambia a «tarjeta protegida».
            sub_key: if f.gate_clear {
                "hero.verified_sub"
            } else {
                "gate.strip_not_ready"
            },
        };
    }
    if f.route_ready {
        return Headline {
            icon: HeadIcon::SdCard,
            tone: HeadlineTone::Accent,
            title_key: "hero.ready_title",
            sub_key: "hero.ready_sub",
        };
    }
    Headline {
        icon: HeadIcon::SdCard,
        tone: HeadlineTone::Neutral,
        title_key: "hero.empty_title",
        sub_key: "hero.empty_sub",
    }
}

impl NativeApp {
    /// Los hechos del titular, derivados de los valores (nunca del texto).
    pub(crate) fn headline_facts(&self) -> HeadlineFacts {
        HeadlineFacts {
            copying: self.current_job_id.is_some() && self.job_is_copy(),
            failed: self.ingest_failed(),
            stopped: matches!(self.ingest_outcome, Some(IngestOutcome::Stopped)),
            verified: self.release_verified(),
            released: self.released,
            route_ready: self.physical_route_ready(),
            gate_clear: self.release_gate_clear,
        }
    }
}
