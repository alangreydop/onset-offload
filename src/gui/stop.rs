//! Detener y deshacer: the Stop
//! button on the running job, the Keep / Undo choice after a stopped or failed
//! intake, and the paused queue's Resume. The decisions themselves live in the
//! runner (`stop_job`, `resume_queue`) and in `crate::undo`; this module only
//! asks the operator and reports.

use std::path::Path;

use super::*;
use crate::server::runner::{queue_paused, resume_queue, stop_job};

/// A stopped or failed ingest whose files the operator may keep or undo.
pub(crate) struct PendingUndo {
    pub job_id: String,
    pub text: String,
}

/// Text for the Undo dialog: what an undo would delete, and where.
pub(crate) fn undo_offer_text(plan: &crate::undo::UndoPlan) -> String {
    let mut roots: Vec<String> = plan
        .delete_files
        .iter()
        .filter_map(|(path, _)| volume_of(path))
        .collect();
    roots.sort();
    roots.dedup();
    trf(
        "dialog.undo_offer",
        &[
            ("files", &plan.delete_files.len().to_string()),
            ("size", &format!("{:.2} GB", plan.bytes() as f64 / 1e9)),
            ("roots", &roots.join("\n")),
        ],
    )
}

/// `/Volumes/<name>` for a path on an external disk, the path's first two
/// components otherwise — enough for the operator to recognise the disk.
fn volume_of(path: &Path) -> Option<String> {
    let mut parts = path.components();
    let first = parts.next()?;
    let second = parts.next()?;
    let third = parts.next();
    let head: std::path::PathBuf = match (second.as_os_str().to_str(), third) {
        (Some("Volumes"), Some(name)) => [first, second, name].iter().collect(),
        _ => [first, second].iter().collect(),
    };
    Some(head.display().to_string())
}

fn confirm_stop() -> bool {
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Warning)
        .set_title(crate::branding::app_name())
        .set_description(tr("dialog.confirm_stop"))
        .set_buttons(rfd::MessageButtons::YesNo)
        .show()
        == rfd::MessageDialogResult::Yes
}

impl NativeApp {
    /// "Detener" on the job card: confirm, then stop the job's whole process
    /// tree. The outcome (and the Keep/Undo offer) arrives through the poll.
    pub(crate) fn request_stop(&mut self) {
        let Some(job_id) = self.current_job_id.clone() else {
            return;
        };
        if !confirm_stop() {
            return;
        }
        match stop_job(&job_id) {
            Ok(()) => self.set_status(StatusTone::Running, tr("status.stopping")),
            Err(err) => self.set_status(StatusTone::Fail, err),
        }
    }

    /// After a stopped/failed intake: show what an undo would delete and let
    /// the operator choose. Undo runs as its own job (`workflow undo-ingest`)
    /// so its output lands in the log like any other action.
    pub(crate) fn offer_undo(&mut self, job_id: &str, snapshot: &Path) {
        let Ok(snap) = crate::undo::load_snapshot(snapshot) else {
            return;
        };
        let claim = match crate::undo::load_claim(&crate::undo::claim_path(snapshot)) {
            Ok(claim) => claim,
            Err(reason) => {
                self.set_status(
                    StatusTone::Warn,
                    trf("status.undo_refused", &[("reason", &reason)]),
                );
                return;
            }
        };
        let plan = crate::undo::plan_undo(&snap, claim.as_ref(), false);
        if let Some(reason) = &plan.refusal {
            self.set_status(
                StatusTone::Warn,
                trf("status.undo_refused", &[("reason", reason)]),
            );
            return;
        }
        if plan.delete_files.is_empty() && plan.delete_dirs.is_empty() {
            self.set_status(StatusTone::Warn, tr("status.undo_nothing"));
            return;
        }
        self.pending_undo = Some(PendingUndo {
            job_id: job_id.to_string(),
            text: undo_offer_text(&plan),
        });
    }

    /// The Keep / Undo choice. Undo is held, not clicked, because it deletes
    /// files; Escape keeps them. While it is open the rest of the window is
    /// out of reach, like the system dialog it replaces.
    pub(crate) fn undo_modal(&mut self, ctx: &egui::Context) {
        let Some(pending) = &self.pending_undo else {
            return;
        };
        let mut undo = false;
        let mut keep = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let frame = egui::Frame::popup(&ctx.global_style())
            .fill(SURFACE_1())
            .inner_margin(egui::Margin::same(20));
        let modal = egui::Modal::new(egui::Id::new("undo_modal")).frame(frame);
        modal.show(ctx, |ui| {
            ui.set_width(440.0);
            ui.add_space(SPACE_2);
            ui.label(RichText::new(&pending.text).size(13.0).color(TEXT()));
            ui.add_space(SPACE_4);
            ui.horizontal(|ui| {
                undo = hold_button(
                    ui,
                    "undo_ingest",
                    tr("dialog.undo_button"),
                    FAIL(),
                    ACCENT_INK,
                    0.0,
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    keep |= ui
                        .add(styled_button(
                            tr("dialog.keep_button"),
                            ButtonTone::Solid,
                            0.0,
                            WEIGHT_SEMIBOLD,
                        ))
                        .clicked();
                });
            });
        });
        self.settle_undo(undo, keep);
    }

    /// Keep wins over Undo if both arrive in the same frame.
    fn settle_undo(&mut self, undo: bool, keep: bool) {
        if !undo && !keep {
            return;
        }
        let Some(PendingUndo { job_id, .. }) = self.pending_undo.take() else {
            return;
        };
        if keep {
            self.set_status(StatusTone::Warn, tr("status.kept"));
            return;
        }
        let undo_job = engine_job(vec![
            "workflow".to_string(),
            "undo-ingest".to_string(),
            "--job".to_string(),
            job_id,
        ]);
        self.current_job_id = Some(undo_job.clone());
        self.current_job_action = None;
        self.log.clear();
        self.set_status(
            StatusTone::Running,
            trf("status.undo_launched", &[("job_id", &undo_job)]),
        );
    }

    /// Shown in the queue panel while a stop keeps the queue paused.
    pub(crate) fn queue_paused_row(&mut self, ui: &mut egui::Ui) {
        if !queue_paused() {
            return;
        }
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(tr("queue.paused"))
                    .size(13.0)
                    .color(TEXT_SOFT()),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(tr("queue.resume")).clicked() {
                    resume_queue();
                    self.set_status(StatusTone::Idle, tr("queue.resumed"));
                }
            });
        });
        ui.add_space(6.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn keeping_wins_and_never_launches_an_undo() {
        let mut app = NativeApp::new();
        let offer = || PendingUndo {
            job_id: "job-1".to_string(),
            text: String::new(),
        };
        app.pending_undo = Some(offer());
        app.settle_undo(false, false);
        assert!(app.pending_undo.is_some(), "closed without an answer");
        app.settle_undo(true, true);
        assert!(app.pending_undo.is_none());
        assert!(app.current_job_id.is_none(), "an undo was launched");
        assert_eq!(app.status, tr("status.kept"));
    }

    #[test]
    fn undo_offer_names_the_disks_the_files_and_the_size() {
        let plan = crate::undo::UndoPlan {
            delete_files: vec![
                (
                    PathBuf::from("/Volumes/EXT SSD1/01_PRODUCTION/D/C/a.mp4"),
                    1_500_000_000,
                ),
                (
                    PathBuf::from("/Volumes/DRIVE 2/01_PRODUCTION/D/C/a.mp4"),
                    1_500_000_000,
                ),
                (PathBuf::from("/Volumes/EXT SSD1/09_REPORTS/D/r.json"), 10),
            ],
            ..Default::default()
        };
        let text = undo_offer_text(&plan);
        assert!(text.contains("3"), "{text}");
        assert!(text.contains("3.00 GB"), "{text}");
        assert!(text.contains("/Volumes/EXT SSD1"), "{text}");
        assert!(text.contains("/Volumes/DRIVE 2"), "{text}");
        assert_eq!(
            text.matches("/Volumes/EXT SSD1").count(),
            1,
            "each disk once: {text}"
        );
    }
}
