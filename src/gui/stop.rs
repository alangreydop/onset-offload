//! Detener y deshacer: the Stop
//! button on the running job, the Keep / Undo choice after a stopped or failed
//! intake, and the paused queue's Resume. The decisions themselves live in the
//! runner (`stop_job`, `resume_queue`) and in `crate::undo`; this module only
//! asks the operator and reports.

use std::path::Path;

use super::*;
use crate::server::runner::{queue_paused, resume_queue, stop_job};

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
            Ok(()) => self.status = tr("status.stopping").to_string(),
            Err(err) => self.status = err,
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
                self.status = trf("status.undo_refused", &[("reason", &reason)]);
                return;
            }
        };
        let plan = crate::undo::plan_undo(&snap, claim.as_ref(), false);
        if let Some(reason) = &plan.refusal {
            self.status = trf("status.undo_refused", &[("reason", reason)]);
            return;
        }
        if plan.delete_files.is_empty() && plan.delete_dirs.is_empty() {
            self.status = tr("status.undo_nothing").to_string();
            return;
        }
        let choice = rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Warning)
            .set_title(crate::branding::app_name())
            .set_description(undo_offer_text(&plan))
            .set_buttons(rfd::MessageButtons::OkCancelCustom(
                tr("dialog.undo_button").to_string(),
                tr("dialog.keep_button").to_string(),
            ))
            .show();
        let undo = matches!(&choice, rfd::MessageDialogResult::Custom(label) if label == tr("dialog.undo_button"))
            || choice == rfd::MessageDialogResult::Ok;
        if !undo {
            self.status = tr("status.kept").to_string();
            return;
        }
        let undo_job = engine_job(vec![
            "workflow".to_string(),
            "undo-ingest".to_string(),
            "--job".to_string(),
            job_id.to_string(),
        ]);
        self.current_job_id = Some(undo_job.clone());
        self.current_job_action = None;
        self.log.clear();
        self.status = trf("status.undo_launched", &[("job_id", &undo_job)]);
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
                    self.status = tr("queue.resumed").to_string();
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
