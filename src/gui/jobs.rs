//! Job orchestration: launching engine actions, polling the runner,
//! volume refresh, folder pickers and config persistence — every
//! mutation that talks to the engine or the filesystem.

use super::*;

impl NativeApp {
    pub(crate) fn refresh_locations_if_due(&mut self) {
        if !self.auto_refresh {
            return;
        }
        if self.last_location_refresh.elapsed() < LOCATION_REFRESH_INTERVAL {
            return;
        }
        self.last_location_refresh = Instant::now();
        let next = list_storage_locations(&self.config);
        let signature = locations_signature(&next);
        if signature != self.location_signature {
            self.locations = next;
            self.location_signature = signature;
            self.prune_stale_path_state();
            // B05 (auditoría 2026-07-09): un cambio de topología de volúmenes
            // — desmontar la tarjeta verificada y montar OTRA, aunque sea en
            // la misma ruta — invalida la prueba de copia. Sin esto, el gate
            // "Liberar tarjeta" seguía verde para una tarjeta jamás copiada
            // (el release_check solo audita el DESTINO; es incapaz de ver el
            // swap). Residual conocido: dos tarjetas con nombre idéntico dan
            // la misma signature (name|path|project_path) y no se distinguen.
            self.copy_verified = false;
            self.verified_identity = None;
            self.launch_identity = None;
            self.released = false;
        }
        // P1.7: same cadence — the DIT edits workflow_log.md by hand in a
        // separate text editor, so the app must notice on its own, not only
        // right after a job finishes.
        self.refresh_release_gate_clear();
    }

    /// Turn the runner's word for a job into what the window says about it. The
    /// runner's words are the same in every language.
    pub(crate) fn apply_job_status(&mut self, status: &str, job_id: &str) {
        let ingest = matches!(self.current_job_action, Some(NativeAction::Ingest));
        let (tone, text) = match status {
            "running" => (
                StatusTone::Running,
                trf("job.status_running", &[("job_id", job_id)]),
            ),
            "finished" => (StatusTone::Ok, tr("job.status_done").to_string()),
            "failed" => (StatusTone::Fail, tr("job.status_failed").to_string()),
            "cancelled" => (StatusTone::Warn, tr("job.status_cancelled").to_string()),
            // The result is unknown: never present that as a good end.
            "missing" => (StatusTone::Fail, tr("job.status_missing").to_string()),
            other => (
                StatusTone::Warn,
                trf("job.status_other", &[("other", other)]),
            ),
        };
        self.set_status(tone, text);
        if ingest {
            // Keep the plan for clip review, but its roll may have been used.
            if status != "running" {
                self.plan_used = true;
                self.review_rows_key.clear();
            }
            match status {
                "failed" | "missing" => {
                    let reason = failure_text(&self.log);
                    let hint = log_hint(&self.log);
                    self.ingest_outcome = Some(IngestOutcome::Failed { reason, hint });
                }
                "cancelled" => self.ingest_outcome = Some(IngestOutcome::Stopped),
                "finished" => self.ingest_outcome = None,
                _ => {}
            }
        } else if self.current_job_action.is_none() && status == "finished" {
            // An undo that worked leaves nothing pending.
            self.ingest_outcome = None;
        }
    }

    /// Show a queued ingest that the runner started on its own.
    pub(crate) fn attach_queued_ingest(&mut self, id: String) {
        if self.ingest_failed() {
            // The next card takes over the screen: keep the failed one in
            // sight.
            self.failed_before = Some(
                self.failed_source
                    .clone()
                    .unwrap_or_else(|| tr("label.card_fallback").to_string()),
            );
        }
        self.ingest_outcome = None;
        self.released = false;
        self.copy_verified = false;
        self.active_route = None;
        self.current_job_id = Some(id);
        self.current_job_action = Some(NativeAction::Ingest);
        self.log.clear();
    }

    pub(crate) fn poll_job_if_due(&mut self) {
        // Keep or Undo comes first: attaching to the next queued job here
        // would let the undo take its place on the job card.
        if self.pending_undo.is_some() || self.last_job_poll.elapsed() < JOB_POLL_INTERVAL {
            return;
        }
        self.last_job_poll = Instant::now();
        if self.current_job_id.is_none() {
            // a chained queued job starts INSIDE the runner's
            // worker thread when the previous one settles — its id is never
            // handed back through `run_action`. Without this, the job
            // card/progress bar/log would go dark on the 2nd+ queued intake
            // even though it's genuinely running (any_job_running() true).
            // V1 only ever queues Ingest, so that's the action re-attached.
            let Some(id) = running_job_id() else {
                return;
            };
            self.attach_queued_ingest(id);
        }
        let Some(job_id) = self.current_job_id.clone() else {
            return;
        };
        let job = get_job(&job_id);
        // Queued ingests start inside the runner thread. Recover the physical
        // identity frozen when they were queued from their immutable metadata
        // instead of attributing them to whatever is currently mounted.
        if matches!(self.current_job_action, Some(NativeAction::Ingest)) {
            if self.active_route.is_none() {
                self.active_route = job.get("metadata").map(IntakeRoute::from_config);
            }
            self.launch_identity = job
                .get("metadata")
                .and_then(|meta| meta.get("_gate_identity"))
                .and_then(|value| serde_json::from_value(value.clone()).ok());
        }
        self.log = job
            .get("output")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        self.current_progress = job.get("progress").and_then(Progress::from_value);
        let status = job
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("running");
        self.apply_job_status(status, &job_id);
        if status != "running" {
            // R6: a stopped or failed intake offers Keep / Undo once it has
            // settled (the runner already recorded how it ended).
            let undo_offer = (matches!(self.current_job_action, Some(NativeAction::Ingest))
                && matches!(status, "cancelled" | "failed"))
            .then(|| {
                job.get("snapshot")
                    .and_then(Value::as_str)
                    .map(std::path::PathBuf::from)
            })
            .flatten();
            if self.ingest_failed() {
                self.failed_source = job
                    .get("metadata")
                    .and_then(|meta| meta.get("source"))
                    .and_then(Value::as_str)
                    .map(str::to_string);
            }
            // P1.7: only a genuinely verified copy may unlock release —
            // ReleaseCheck is informational-only (AGENTS.md) and must never
            // flip this by itself. See `job_marks_copy_verified` doc.
            let cmd: Vec<String> = job
                .get("cmd")
                .and_then(|value| serde_json::from_value(value.clone()).ok())
                .unwrap_or_default();
            if crate::gui_model::job_marks_copy_verified(self.current_job_action, status, &cmd) {
                // Wave 3: el éxito del job solo se acredita si la identidad
                // al COMPLETAR coincide con la identidad al LANZAR. Si el
                // operador cambió cámara/roll/roots entre el lanzamiento y
                // la completitud, no se acredita la copia a la config actual.
                let current_identity = self.current_gate_identity();
                let launch_matches = current_identity
                    .as_ref()
                    .map(|current| self.launch_identity.as_ref() == Some(current))
                    .unwrap_or(false);
                if launch_matches {
                    self.copy_verified = true;
                    // Checked again against the card, and it matches.
                    self.ingest_outcome = None;
                    // B05: la verificación queda ligada a la identidad EXACTA
                    // de esta ingesta (fuente/roots/cámara/roll/jornada).
                    self.verified_identity = current_identity.ok();
                    if matches!(self.current_job_action, Some(NativeAction::Ingest)) {
                        self.verified_at = Some(Instant::now());
                    }
                } else {
                    // Drift: el job se completó pero la config cambió. No
                    // acreditar la copia; el operador debe re-verificar.
                    self.copy_verified = false;
                    self.verified_identity = None;
                }
            }
            // Either job kind can change what's on disk (a copy, or a
            // freshly-edited checklist the DIT saved right before running
            // Release Check) — refresh immediately rather than waiting up
            // to LOCATION_REFRESH_INTERVAL for the next periodic tick.
            self.refresh_release_gate_clear();
            self.current_job_id = None;
            self.current_job_action = None;
            self.current_progress = None;
            self.active_route = None;
            if let Some(snapshot) = undo_offer {
                self.offer_undo(&job_id, &snapshot);
            }
        }
    }

    pub(crate) fn save_current_config(&mut self) -> bool {
        match save_config(&self.config) {
            Ok(()) => true,
            Err(err) => {
                self.set_status(
                    StatusTone::Fail,
                    trf("error.save_config_failed", &[("err", &err.to_string())]),
                );
                false
            }
        }
    }

    /// v3.5 "Elegir…" (row 2 of `volume_card`): opens the native picker
    /// rooted at this volume's current effective path, then commits whatever
    /// was chosen through `commit_path_override` — replaces the old global
    /// `pick_folder("source"/"root"/"root2")` used by the retired "Asignar
    /// manualmente" section.
    pub(crate) fn choose_volume_path(&mut self, vol_path: &str, natural_project_path: &str) {
        let current = self.effective_dest_path(vol_path, natural_project_path);
        let dialog = if current.trim().is_empty() {
            rfd::FileDialog::new()
                .set_title(tr("dialog.choose_volume_path"))
                .set_directory(vol_path)
        } else {
            rfd::FileDialog::new()
                .set_title(tr("dialog.choose_volume_path"))
                .set_directory(&current)
        };
        let Some(picked) = dialog.pick_folder() else {
            return;
        };
        let selected = picked.to_string_lossy().to_string();
        // P1.6: a genuine bookmark failure (macOS only — NotApplicable/Stored
        // are silent by design) means this selection may not survive a
        // relaunch; the operator should see that now, not discover it later.
        if bookmarks::remember(&selected) == bookmarks::RememberOutcome::Failed {
            self.append_log_line(&trf("bookmark.remember_failed", &[("path", &selected)]));
        }
        self.commit_path_override(vol_path, natural_project_path, &selected);
    }

    pub(crate) fn assign_path(&mut self, field: &str, path: &str) {
        // Another card, another story. Choosing the same one again is not.
        if field == "source" && self.text_value("source") != path {
            self.ingest_outcome = None;
            self.current_plan = None;
        }
        self.config = match field {
            "source" => {
                assign_source_for(self.config.clone(), path, &self.project_form.camera_list())
            }
            "root" | "root2" => assign_destination(self.config.clone(), field, path),
            _ => self.config.clone(),
        };
        self.clear_duplicate_roles(field);
        self.save_current_config();
        self.last_location_refresh = Instant::now() - LOCATION_REFRESH_INTERVAL;
        self.released = false;
        self.copy_verified = false;
        self.maybe_invalidate_plan();
        let text = match field {
            "source" => tr("status.source_assigned"),
            "root" => tr("status.primary_assigned"),
            "root2" => tr("status.backup_assigned"),
            _ => tr("status.path_assigned"),
        };
        self.set_status(StatusTone::Idle, text);
    }

    pub(crate) fn clear_path(&mut self, field: &str) {
        if !matches!(field, "source" | "root" | "root2") {
            return;
        }
        self.config[field] = json!("");
        self.save_current_config();
        self.last_location_refresh = Instant::now() - LOCATION_REFRESH_INTERVAL;
        self.released = false;
        self.copy_verified = false;
        self.maybe_invalidate_plan();
        if field == "source" {
            // Another card, another story.
            self.ingest_outcome = None;
            self.current_plan = None;
        }
        let text = match field {
            "source" => tr("status.source_cleared"),
            "root" => tr("status.primary_cleared"),
            "root2" => tr("status.backup_cleared"),
            _ => tr("status.path_cleared"),
        };
        self.set_status(StatusTone::Idle, text);
    }

    pub(crate) fn run_action(&mut self, action: NativeAction) {
        self.save_current_config();
        match action {
            NativeAction::Doctor | NativeAction::NextRoll => {
                let result = run_sync(&action.runner_args(&self.config), SYNC_TIMEOUT_SECONDS);
                self.log = result
                    .get("output")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let (tone, suffix) = if result.get("ok").and_then(Value::as_bool) == Some(true) {
                    (StatusTone::Ok, "status.ok_suffix")
                } else {
                    (StatusTone::Fail, "status.failed_suffix")
                };
                self.set_status(tone, format!("{} {}", action.label(), tr(suffix)));
            }
            NativeAction::Plan => {
                let result = plan_response(&self.config);
                if result.get("ok").and_then(Value::as_bool) == Some(true) {
                    let empty_plan = json!({});
                    let raw_plan = result.get("plan").unwrap_or(&empty_plan);
                    self.current_plan = Plan::from_value(raw_plan);
                    self.plan_used = false;
                    if self.current_plan.is_some() {
                        self.set_status(StatusTone::Idle, tr("status.plan_computed"));
                    } else {
                        self.log = result
                            .get("output")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        self.set_status(StatusTone::Fail, tr("status.plan_failed"));
                    }
                } else {
                    self.current_plan = None;
                    self.log = result
                        .get("output")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    self.set_status(StatusTone::Fail, tr("status.plan_failed"));
                }
            }
            NativeAction::Ingest => {
                if !ingest_policy(confirm_ingest) {
                    self.set_status(StatusTone::Idle, tr("status.ingest_cancelled"));
                    return;
                }
                // The cmd is frozen NOW: if this ends up queued
                // instead of starting immediately, a later route change in
                // the UI can never affect an intake already waiting in line.
                let cmd = card_intake_cmd(&self.config);
                let label = self.ingest_queue_label();
                let launch_identity = self.current_gate_identity().ok();
                let mut metadata = self.config.clone();
                metadata["_gate_identity"] = launch_identity
                    .as_ref()
                    .and_then(|identity| serde_json::to_value(identity).ok())
                    .unwrap_or(Value::Null);
                match enqueue_or_start(label, cmd, Some(metadata)) {
                    EnqueueResult::Started(job_id) => {
                        self.released = false;
                        self.copy_verified = false;
                        // Wave 3: capturar la identidad al LANZAR, no al
                        // completar. Si el operador cambia campos entre el
                        // lanzamiento y la completitud, el éxito del job A
                        // no se acredita a la config B.
                        self.launch_identity = launch_identity;
                        self.active_route = Some(IntakeRoute::from_config(&self.config));
                        self.current_job_id = Some(job_id.clone());
                        self.current_job_action = Some(action);
                        self.ingest_outcome = None;
                        self.failed_before = None;
                        self.set_status(
                            StatusTone::Running,
                            trf("status.ingest_launched", &[("job_id", &job_id)]),
                        );
                        self.log.clear();
                    }
                    EnqueueResult::Queued(position) => {
                        self.set_status(
                            StatusTone::Running,
                            trf(
                                "status.ingest_queued",
                                &[("position", &position.to_string())],
                            ),
                        );
                    }
                }
            }
            NativeAction::MakeProxies
            | NativeAction::DaySyncPrep
            | NativeAction::TranscribeSound
            | NativeAction::ReleaseCheck
            | NativeAction::ReleaseVerify => {
                if matches!(
                    action,
                    NativeAction::ReleaseCheck | NativeAction::ReleaseVerify
                ) {
                    self.copy_verified = false;
                }
                // Freeze physical identity before spawning release-verify so
                // even a very fast settle cannot race ahead of the snapshot.
                let release_launch = matches!(action, NativeAction::ReleaseVerify)
                    .then(|| self.current_gate_identity().ok())
                    .flatten();
                let job_id = engine_job(action.runner_args(&self.config));
                if matches!(action, NativeAction::ReleaseVerify) {
                    self.launch_identity = release_launch;
                }
                self.current_job_id = Some(job_id.clone());
                self.current_job_action = Some(action);
                self.set_status(
                    StatusTone::Running,
                    format!(
                        "{} {}",
                        action.label(),
                        trf("status.launched_suffix", &[("job_id", &job_id)])
                    ),
                );
                self.log.clear();
            }
        }
    }
}

pub(crate) fn confirm_close_with_job() -> bool {
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Warning)
        .set_title(crate::branding::app_name())
        .set_description(tr("dialog.close_with_job_running"))
        .set_buttons(rfd::MessageButtons::YesNo)
        .show()
        == rfd::MessageDialogResult::Yes
}

pub(crate) fn confirm_ingest() -> bool {
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Warning)
        .set_title(crate::branding::app_name())
        .set_description(tr("dialog.confirm_ingest"))
        .set_buttons(rfd::MessageButtons::YesNo)
        .show()
        == rfd::MessageDialogResult::Yes
}
