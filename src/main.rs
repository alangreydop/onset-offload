//! onset-offload: one binary for the whole offload and QC toolchain.
//!   onset-offload workflow {doctor,next-roll,plan,card-intake,day-sync-prep}
//!   onset-offload offload  {newday,ingest,verify}
//!   onset-offload ascmhl   {create,verify}
//!   onset-offload proxy / onset-offload report / onset-offload server

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};

use onset_offload::{
    ascmhl, gui_model::VolumeIdentityResolver, offload, project, proxy, release_check, report,
    server::paths::NativeVolumeIdentityResolver, sync, transcribe, workflow,
};

#[derive(Parser)]
#[command(
    name = "onset-offload",
    about = "Offload & QC workflow toolchain for DITs"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Repeatable DIT workflow runner
    Workflow {
        #[command(subcommand)]
        command: WorkflowCommand,
    },
    /// Verified offload Plan B
    Offload {
        #[command(subcommand)]
        command: OffloadCommand,
    },
    /// ASC MHL MD5 generator/verifier
    Ascmhl {
        #[command(subcommand)]
        command: AscmhlCommand,
    },
    /// Immediate proxy generator
    Proxy(ProxyArgs),
    /// Camera report (HTML + PDF)
    Report {
        #[command(subcommand)]
        command: ReportCommand,
    },
    /// Inspect/author the per-project profile (project.json)
    Project {
        #[command(subcommand)]
        command: ProjectCommand,
    },
    /// Native desktop window (Rust egui)
    #[cfg(feature = "gui")]
    App(AppArgs),
}

#[derive(Subcommand)]
enum ProjectCommand {
    /// Print the resolved project.json path (ONSET_PROJECT or the data dir)
    Path,
    /// Print the active project profile as JSON (the seed default if none)
    Show,
    /// Write the seed project.json so it can be edited; needs --force to overwrite
    Init {
        #[arg(long)]
        force: bool,
    },
}

#[derive(Args)]
struct CommonPaths {
    /// mounted card/source path, e.g. /Volumes/Untitled
    #[arg(long)]
    source: Option<String>,
    /// Project root (primary destination)
    #[arg(long)]
    root: Option<String>,
    /// optional second root, copied in parallel
    #[arg(long)]
    root2: Option<String>,
}

#[derive(Args)]
struct Identity {
    /// YYYY-MM-DD
    #[arg(long)]
    date: String,
    /// EP101, Block01, B01...
    #[arg(long)]
    episode_block: String,
    /// Day01
    #[arg(long)]
    day: String,
    /// MU, DU, SU...
    #[arg(long)]
    unit: String,
}

#[derive(Subcommand)]
enum WorkflowCommand {
    /// check local tools, apps, root and source
    Doctor {
        #[command(flatten)]
        paths: CommonPaths,
    },
    /// print next free roll/card name for a camera day
    NextRoll {
        #[command(flatten)]
        paths: CommonPaths,
        #[command(flatten)]
        identity: Identity,
        #[arg(long)]
        camera: String,
        #[arg(long, default_value = "camera")]
        media_kind: String,
    },
    /// undo a stopped or failed card-intake from its pre-intake snapshot
    /// (deletes only what that intake created; never the card)
    UndoIngest {
        /// job id; the snapshot is read from the app's data dir
        #[arg(long)]
        job: Option<String>,
        /// explicit path to the job's snapshot.json
        #[arg(long)]
        snapshot: Option<PathBuf>,
        /// list what would be deleted and delete nothing
        #[arg(long)]
        dry_run: bool,
        /// the app died mid-intake (no end time recorded): undo anyway
        #[arg(long)]
        assume_ended: bool,
    },
    /// print derived shootday, resolved roll and output paths as JSON
    Plan {
        #[command(flatten)]
        paths: CommonPaths,
        #[command(flatten)]
        identity: Identity,
        #[arg(long)]
        camera: String,
        #[arg(long, default_value = "auto")]
        roll: String,
        #[arg(long, default_value = "camera")]
        media_kind: String,
        /// probe real write speed per destination (writes a temp 64 MB file)
        #[arg(long)]
        probe_speed: bool,
    },
    /// prepare day, copy, hash, report, proxies, and write the card log
    CardIntake {
        #[command(flatten)]
        paths: CommonPaths,
        #[command(flatten)]
        identity: Identity,
        #[arg(long)]
        camera: String,
        #[arg(long)]
        roll: String,
        #[arg(long, default_value = "camera")]
        media_kind: String,
        #[arg(long)]
        pdf: bool,
        #[arg(long)]
        force: bool,
        #[arg(long)]
        skip_newday: bool,
        #[arg(long)]
        copy_plan_b: bool,
        #[arg(long)]
        asc_mhl: bool,
        #[arg(long)]
        make_proxies: bool,
        #[arg(long, default_value = "editorial")]
        proxy_profile: String,
        /// QC: minimum acceptable width; 0 (default) disables the check so no
        /// non-UHD shoot gets spurious per-clip warnings (see roadmap Bug 14.2).
        #[arg(long, default_value_t = 0)]
        expected_width: i64,
        /// QC: minimum acceptable height; 0 (default) disables the check.
        #[arg(long, default_value_t = 0)]
        expected_height: i64,
        /// QC: required fps; unset (default) disables the check.
        #[arg(long)]
        expected_fps: Option<f64>,
        /// re-read each source file after copy and confirm it still matches the
        /// pre-copy hash (catches a degrading card/reader); off by default
        #[arg(long)]
        verify_source: bool,
        /// keep the operator's primary/backup order even if the backup measures
        /// clearly faster (default: fastest disk becomes primary)
        #[arg(long)]
        keep_root_order: bool,
    },
    /// generate video proxies for every camera roll already on disk for the day
    MakeProxies {
        #[command(flatten)]
        paths: CommonPaths,
        #[command(flatten)]
        identity: Identity,
        /// editorial (ProRes), review (H.264) or both
        #[arg(long, default_value = "editorial")]
        profile: String,
        /// re-transcode even if a proxy already exists
        #[arg(long)]
        force: bool,
    },
    /// generate day-level XML/CSV package for sync prep
    DaySyncPrep {
        #[command(flatten)]
        paths: CommonPaths,
        #[command(flatten)]
        identity: Identity,
        #[arg(long, default_value = "fcp7")]
        xml_format: String,
        /// auto or timeline FPS fallback, e.g. 25
        #[arg(long, default_value = "auto")]
        fps: String,
    },
    /// validate day readiness (structure, MHL, reports); does NOT sign the gate
    ReleaseCheck {
        #[command(flatten)]
        paths: CommonPaths,
        #[command(flatten)]
        identity: Identity,
    },
    /// FULL verification: structural check + re-hash every roll on every root.
    /// Heavier than release-check but proves bytes are intact, not just present.
    /// Does NOT sign the gate — human DIT/Post sign-off is always required.
    ReleaseVerify {
        #[command(flatten)]
        paths: CommonPaths,
        #[command(flatten)]
        identity: Identity,
    },
    /// transcribe Sound_Media WAVs with whisper.cpp (falls back to the card)
    TranscribeSound {
        #[command(flatten)]
        paths: CommonPaths,
        #[arg(long)]
        date: Option<String>,
        #[arg(long)]
        episode_block: Option<String>,
        #[arg(long)]
        day: Option<String>,
        #[arg(long)]
        unit: Option<String>,
        #[arg(long, default_value = "es")]
        language: String,
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        whisper_bin: Option<String>,
        #[arg(long)]
        force: bool,
        /// download ggml-<NAME>.bin to the models dir (e.g. small, large-v3-turbo)
        #[arg(long)]
        download_model: Option<String>,
    },
}

#[derive(Subcommand)]
enum OffloadCommand {
    /// crea esqueleto de jornada (layout Netflix FI)
    Newday {
        #[arg(long)]
        root: String,
        #[arg(long)]
        date: String,
        #[arg(long)]
        episode_block: String,
        #[arg(long)]
        day: String,
        #[arg(long)]
        unit: String,
        #[arg(long)]
        dry_run: bool,
    },
    /// copia + verifica + checksum + manifest
    Ingest {
        #[arg(long)]
        root: String,
        #[arg(long)]
        root2: Option<String>,
        #[arg(long)]
        shootday: String,
        #[arg(long)]
        camera: String,
        #[arg(long)]
        roll: Option<String>,
        #[arg(long)]
        source: String,
        #[arg(long, default_value = "netflix-fi")]
        layout: String,
        #[arg(long, default_value = "camera")]
        media_kind: String,
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        overwrite: bool,
        #[arg(long)]
        parallel_destinations: bool,
        /// re-read each source file after copy and confirm it still matches the
        /// pre-copy hash (catches a degrading card/reader); off by default
        #[arg(long)]
        verify_source: bool,
        /// force a clean copy, ignoring any resumable checkpoint from a prior
        /// interrupted ingest; resume is ON by default
        #[arg(long)]
        no_resume: bool,
    },
    /// re-verifica contra el checksum interno
    Verify {
        #[arg(long)]
        root: String,
        #[arg(long)]
        shootday: String,
        #[arg(long)]
        camera: String,
        #[arg(long)]
        roll: String,
        #[arg(long, default_value = "netflix-fi")]
        layout: String,
        #[arg(long, default_value = "camera")]
        media_kind: String,
    },
    /// restaura un roll verificado desde backup a un nuevo root
    Restore {
        #[arg(long)]
        source_root: String,
        #[arg(long)]
        dest_root: String,
        #[arg(long)]
        shootday: String,
        #[arg(long)]
        roll: String,
        #[arg(long, default_value = "netflix-fi")]
        layout: String,
        #[arg(long, default_value = "camera")]
        media_kind: String,
        #[arg(long)]
        overwrite: bool,
    },
}

#[derive(Subcommand)]
enum AscmhlCommand {
    /// create Camera_Media/<roll>/ascmhl/<roll>.mhl
    Create {
        #[arg(long)]
        roll_dir: String,
        #[arg(long)]
        roll: String,
        #[arg(long)]
        output: Option<String>,
        #[arg(long)]
        force: bool,
        #[arg(long, default_value = "DIT")]
        author: String,
        #[arg(long)]
        location: Option<String>,
        #[arg(long)]
        comment: Option<String>,
    },
    /// verify files against ASC MHL MD5 records
    Verify {
        #[arg(long)]
        roll_dir: String,
        #[arg(long)]
        roll: String,
        #[arg(long)]
        mhl: Option<String>,
    },
}

#[derive(Args)]
struct ProxyArgs {
    #[arg(long)]
    root: String,
    #[arg(long)]
    shootday: String,
    #[arg(long)]
    camera: String,
    #[arg(long)]
    roll: String,
    #[arg(long)]
    source: Option<String>,
    #[arg(long, default_value = "editorial")]
    profile: String,
    #[arg(long, default_value_t = 25)]
    fps: i64,
    #[arg(long)]
    force: bool,
    #[arg(long)]
    limit: Option<usize>,
}

#[derive(Subcommand)]
enum ReportCommand {
    /// Full report: probe media, thumbnails, CSV/ALE/XML/HTML (the original
    /// `onset-offload report` behavior, now under an explicit subcommand name)
    Generate(ReportArgs),
    /// Rewrite CSV/ALE/HTML from an existing `data.json` + `review.json`
    /// — never re-probes media, never touches the OCF roll
    ApplyReview(ApplyReviewArgs),
}

#[derive(Args)]
struct ApplyReviewArgs {
    /// The report's own output dir — the same `output` `report generate`
    /// wrote to (contains `Report Data/data.json`); `review.json` itself
    /// lives one level up, at the roll dir (see `report::apply_review`).
    #[arg(long)]
    report_dir: String,
}

#[derive(Args)]
struct ReportArgs {
    #[arg(long)]
    source: String,
    #[arg(long)]
    output: Option<String>,
    #[arg(long)]
    root: Option<String>,
    #[arg(long)]
    shootday: String,
    #[arg(long)]
    camera: String,
    #[arg(long)]
    roll: String,
    #[arg(long, default_value = "Proyecto")]
    project: String,
    #[arg(long)]
    pdf: bool,
    #[arg(long)]
    no_thumbnails: bool,
    #[arg(long)]
    no_color_metadata: bool,
    #[arg(long)]
    force: bool,
    #[arg(long)]
    limit: Option<usize>,
    #[arg(long, default_value_t = 3840)]
    expected_width: i64,
    #[arg(long, default_value_t = 2160)]
    expected_height: i64,
    #[arg(long, default_value_t = 25.0)]
    expected_fps: f64,
}

#[cfg(feature = "gui")]
#[derive(Args)]
struct AppArgs {
    #[arg(long, default_value = "127.0.0.1")]
    host: String,
    #[arg(long, default_value_t = 8765)]
    port: u16,
}

fn fail(message: impl std::fmt::Display) -> ExitCode {
    eprintln!("ERROR: {message}");
    ExitCode::from(2)
}

fn gb(bytes: u64) -> String {
    format!("{:.2} GB", bytes as f64 / 1e9)
}

/// `workflow undo-ingest`: the same undo the
/// app offers after a Detener, for when the app is gone (closed, killed).
fn undo_ingest_main(
    job: Option<String>,
    snapshot: Option<PathBuf>,
    dry_run: bool,
    assume_ended: bool,
) -> ExitCode {
    let path = match (snapshot, job) {
        (Some(path), _) => path,
        (None, Some(id)) => onset_offload::undo::snapshot_path(&id),
        (None, None) => return fail("indica --job <id> o --snapshot <ruta>"),
    };
    let snap = match onset_offload::undo::load_snapshot(&path) {
        Ok(snap) => snap,
        Err(err) => return fail(err),
    };
    let plan = onset_offload::undo::plan_undo(&snap, assume_ended);
    println!(
        "Deshacer el volcado {}: {} ficheros ({}) y hasta {} carpetas",
        snap.job_id,
        plan.delete_files.len(),
        gb(plan.bytes()),
        plan.delete_dirs.len()
    );
    for (file, size) in &plan.delete_files {
        println!("  BORRAR    {} ({size} bytes)", file.display());
    }
    for dir in &plan.delete_dirs {
        println!("  CARPETA   {} (solo si queda vacía)", dir.display());
    }
    for (kept, why) in &plan.kept {
        println!("  CONSERVAR {} — {why}", kept.display());
    }
    for (scope, why) in &plan.skipped_scopes {
        println!("  OMITIDO   {} — {why}", scope.display());
    }
    if let Some(reason) = &plan.refusal {
        return fail(format!("NO SE DESHACE: {reason}"));
    }
    if dry_run {
        println!("Simulacro: no se ha borrado nada.");
        return ExitCode::SUCCESS;
    }
    match onset_offload::undo::execute_undo(&plan) {
        Ok(report) => {
            println!(
                "Deshecho: {} ficheros ({}) y {} carpetas borrados. El origen no se ha tocado.",
                report.deleted_files,
                gb(report.deleted_bytes),
                report.deleted_dirs
            );
            if report.errors.is_empty() {
                ExitCode::SUCCESS
            } else {
                for err in &report.errors {
                    eprintln!("ERROR: {err}");
                }
                ExitCode::FAILURE
            }
        }
        Err(err) => fail(err),
    }
}

fn workflow_main(command: WorkflowCommand) -> ExitCode {
    match command {
        WorkflowCommand::Doctor { paths } => {
            for (label, state) in workflow::doctor(
                paths.root.as_deref(),
                paths.root2.as_deref(),
                paths.source.as_deref(),
            ) {
                println!("{:<24} {state}", format!("{label}:"));
            }
            ExitCode::SUCCESS
        }
        WorkflowCommand::NextRoll {
            paths,
            identity,
            camera,
            media_kind,
        } => {
            let Some(root) = paths.root else {
                return fail("--root es obligatorio");
            };
            let shootday = match workflow::shootday_slug(
                &identity.date,
                &identity.episode_block,
                &identity.day,
                &identity.unit,
            ) {
                Ok(slug) => slug,
                Err(err) => return fail(err),
            };
            let extra: Vec<PathBuf> = paths.root2.iter().map(PathBuf::from).collect();
            let active = project::Project::load(&project::project_path());
            println!(
                "{}",
                workflow::next_roll(
                    &active.layout,
                    &active.roll,
                    &PathBuf::from(root),
                    &shootday,
                    &camera,
                    &extra,
                    &media_kind
                )
            );
            ExitCode::SUCCESS
        }
        WorkflowCommand::Plan {
            paths,
            identity,
            camera,
            roll,
            media_kind,
            probe_speed,
        } => {
            let Some(root) = paths.root else {
                return fail("--root es obligatorio");
            };
            let active = project::Project::load(&project::project_path());
            match workflow::build_plan(
                &root,
                paths.root2.as_deref(),
                &identity.date,
                &identity.episode_block,
                &identity.day,
                &identity.unit,
                &media_kind,
                &camera,
                &roll,
                paths.source.as_deref(),
                probe_speed,
                &active.roll,
                &active.layout,
            ) {
                Ok(plan) => {
                    println!("{}", serde_json::to_string(&plan).unwrap_or_default());
                    ExitCode::SUCCESS
                }
                Err(err) => fail(err),
            }
        }
        WorkflowCommand::CardIntake {
            paths,
            identity,
            camera,
            roll,
            media_kind,
            pdf,
            force,
            skip_newday,
            copy_plan_b,
            asc_mhl,
            make_proxies,
            proxy_profile,
            expected_width,
            expected_height,
            expected_fps,
            verify_source,
            keep_root_order,
        } => {
            let Some(root) = paths.root else {
                return fail("--root es obligatorio");
            };
            let Some(source) = paths.source else {
                return fail("--source es obligatorio");
            };
            let mut request = workflow::CardIntakeRequest {
                source: PathBuf::from(source),
                root: PathBuf::from(root),
                root2: paths.root2.map(PathBuf::from),
                date: identity.date,
                episode_block: identity.episode_block,
                day: identity.day,
                unit: identity.unit,
                camera,
                roll,
                media_kind,
                pdf,
                force,
                skip_newday,
                copy_plan_b,
                asc_mhl,
                make_proxies,
                proxy_profile,
                expected_width,
                expected_height,
                expected_fps,
                verify_source,
                keep_root_order,
                project: project::Project::load(&project::project_path()),
                roll_mode_value: String::new(),
                root_order_lines: Vec::new(),
            };
            match workflow::run_card_intake(&mut request) {
                Ok(outcome) => {
                    println!("Workflow OK");
                    println!("shootday: {}", outcome.shootday);
                    if request.media_kind == "sound" {
                        println!("media: sound");
                    }
                    println!("roll: {}", outcome.roll);
                    if let Some(base) = outcome.report_base {
                        println!("report: {base}");
                    }
                    if let Some(html) = outcome.report_html {
                        println!("html: {html}");
                    }
                    if outcome.proxies_generated {
                        println!("proxies: generated");
                    }
                    for log in outcome.logs {
                        println!("log: {}", log.display());
                    }
                    ExitCode::SUCCESS
                }
                Err(err) => fail(err),
            }
        }
        WorkflowCommand::MakeProxies {
            paths,
            identity,
            profile,
            force,
        } => {
            let Some(root) = paths.root else {
                return fail("--root es obligatorio");
            };
            let req = workflow::MakeProxiesRequest {
                root: PathBuf::from(root),
                root2: paths.root2.filter(|r| !r.is_empty()).map(PathBuf::from),
                date: identity.date,
                episode_block: identity.episode_block,
                day: identity.day,
                unit: identity.unit,
                profile,
                force,
                project: project::Project::load(&project::project_path()),
            };
            match workflow::run_make_proxies(&req) {
                Ok(outcome) => {
                    println!("Proxys OK");
                    println!("shootday: {}", outcome.shootday);
                    println!("rolls: {}", outcome.rolls);
                    println!("clips: {}", outcome.clips_ok);
                    if outcome.rolls == 0 {
                        println!(
                            "{}",
                            onset_offload::strings::trf(
                                "engine.no_camera_rolls",
                                &[("shootday", &outcome.shootday)]
                            )
                        );
                    }
                    ExitCode::SUCCESS
                }
                Err(err) => fail(err),
            }
        }
        WorkflowCommand::DaySyncPrep {
            paths,
            identity,
            xml_format,
            fps,
        } => {
            let Some(root) = paths.root else {
                return fail("--root es obligatorio");
            };
            if xml_format != "fcp7" {
                return fail(format!("--xml-format no soportado: {xml_format}"));
            }
            let shootday = match workflow::shootday_slug(
                &identity.date,
                &identity.episode_block,
                &identity.day,
                &identity.unit,
            ) {
                Ok(slug) => slug,
                Err(err) => return fail(err),
            };
            let mut roots = vec![root];
            if let Some(root2) = paths.root2 {
                if !root2.is_empty() {
                    roots.push(root2);
                }
            }
            let active = project::Project::load(&project::project_path());
            let mut outputs = Vec::new();
            for root in &roots {
                match sync::write_sync_package(
                    &active.layout,
                    &PathBuf::from(root),
                    &shootday,
                    &fps,
                ) {
                    Ok(dir) => outputs.push(dir),
                    Err(err) => return fail(err),
                }
            }
            println!("Sync prep OK");
            println!("shootday: {shootday}");
            for output in outputs {
                println!("sync: {}", output.display());
            }
            ExitCode::SUCCESS
        }
        WorkflowCommand::UndoIngest {
            job,
            snapshot,
            dry_run,
            assume_ended,
        } => undo_ingest_main(job, snapshot, dry_run, assume_ended),
        WorkflowCommand::ReleaseCheck { paths, identity } => {
            let Some(root) = paths.root else {
                return fail("--root es obligatorio");
            };
            let shootday = match workflow::shootday_slug(
                &identity.date,
                &identity.episode_block,
                &identity.day,
                &identity.unit,
            ) {
                Ok(slug) => slug,
                Err(err) => return fail(err),
            };
            let mut roots = vec![PathBuf::from(root)];
            if let Some(root2) = paths.root2 {
                if !root2.is_empty() {
                    roots.push(PathBuf::from(root2));
                }
            }
            let active = project::Project::load(&project::project_path());
            let (faltas, avisos) =
                release_check::release_check_findings(&active.layout, &roots, &shootday);
            println!("Release check {shootday}");
            for root in &roots {
                println!("root: {}", root.display());
            }
            for finding in &faltas {
                println!(
                    "{}",
                    onset_offload::strings::trf("engine.release.falta", &[("finding", finding)])
                );
            }
            for aviso in &avisos {
                println!(
                    "{}",
                    onset_offload::strings::trf("engine.release.aviso", &[("aviso", aviso)])
                );
            }
            if faltas.is_empty() {
                println!("Sin hallazgos.");
            }
            println!(
                "Resultado: {} hallazgos, {} avisos",
                faltas.len(),
                avisos.len()
            );
            println!("{}", release_check::GATE_DISCLAIMER);
            if faltas.is_empty() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            }
        }
        WorkflowCommand::ReleaseVerify { paths, identity } => {
            let Some(root) = paths.root else {
                return fail("--root es obligatorio");
            };
            let shootday = match workflow::shootday_slug(
                &identity.date,
                &identity.episode_block,
                &identity.day,
                &identity.unit,
            ) {
                Ok(slug) => slug,
                Err(err) => return fail(err),
            };
            let mut roots = vec![PathBuf::from(root)];
            if let Some(root2) = paths.root2 {
                if !root2.is_empty() {
                    roots.push(PathBuf::from(root2));
                }
            }
            // The CLI is a diagnostic proof, not the GUI's ceremonial release
            // action. Still bind it to current physical destination identities
            // so a direct invocation cannot report a dual-destination proof
            // for two folders on one device or for an unresolved volume.
            if roots.len() != 2 {
                return fail("release-verify requiere --root y --root2");
            }
            let resolver = NativeVolumeIdentityResolver;
            let primary_volume = resolver.resolve(&roots[0]).map_err(|err| {
                format!("identidad física del destino primario no verificable: {err}")
            });
            let backup_volume = resolver.resolve(&roots[1]).map_err(|err| {
                format!("identidad física del destino backup no verificable: {err}")
            });
            let (Ok(primary_volume), Ok(backup_volume)) = (primary_volume, backup_volume) else {
                return fail("no se puede emitir release-verify sin identidad física estable de ambos destinos");
            };
            if primary_volume.stable_id == backup_volume.stable_id {
                return fail(
                    "release-verify bloqueado: ambos destinos están en el mismo volumen físico",
                );
            }
            let active = project::Project::load(&project::project_path());
            // Step 1: structural release-check (fast).
            let (faltas, avisos) =
                release_check::release_check_findings(&active.layout, &roots, &shootday);
            println!("Release verify {shootday} (full re-hash)");
            for root in &roots {
                println!("root: {}", root.display());
            }
            println!("primary_volume_id: {}", primary_volume.stable_id);
            println!("backup_volume_id: {}", backup_volume.stable_id);
            for finding in &faltas {
                println!(
                    "{}",
                    onset_offload::strings::trf("engine.release.falta", &[("finding", finding)])
                );
            }
            for aviso in &avisos {
                println!(
                    "{}",
                    onset_offload::strings::trf("engine.release.aviso", &[("aviso", aviso)])
                );
            }
            if !faltas.is_empty() {
                println!(
                    "FALLO: {} hallazgos estructurales bloquean la verificación",
                    faltas.len()
                );
                println!("{}", release_check::GATE_DISCLAIMER);
                return ExitCode::from(1);
            }
            // Step 2: full re-hash of every roll on every root.
            let mut verify_errors = Vec::new();
            for root in &roots {
                let rolls =
                    workflow::day_media_rolls(&active.layout, &active.roll, root, &shootday);
                for (roll, media_kind) in &rolls {
                    let roll_dir = workflow::production_roll_dir(
                        &active.layout,
                        root,
                        &shootday,
                        roll,
                        media_kind,
                    );
                    if !roll_dir.exists() {
                        continue;
                    }
                    // Try ascmhl verify (re-hash). If no MHL, try checksum verify.
                    let mhl_path = ascmhl::mhl_path(&roll_dir, roll);
                    if mhl_path.exists() {
                        match ascmhl::verify(&roll_dir, roll, None) {
                            Ok(result) if result.clean() => {
                                println!("OK: {} ({})", roll, root.display());
                            }
                            Ok(result) => {
                                let msg = format!(
                                    "FALLO: {roll} en {} — missing:{} mismatch:{} extra:{}",
                                    root.display(),
                                    result.missing,
                                    result.mismatch,
                                    result.extra
                                );
                                verify_errors.push(msg.clone());
                                println!("{msg}");
                            }
                            Err(e) => {
                                let msg = format!("FALLO: {roll} en {} — {e}", root.display());
                                verify_errors.push(msg.clone());
                                println!("{msg}");
                            }
                        }
                    } else {
                        // Try internal checksum verify.
                        match offload::verify(&active.layout, root, &shootday, roll, media_kind) {
                            Ok(outcome)
                                if outcome.missing == 0
                                    && outcome.mismatch == 0
                                    && outcome.extra == 0 =>
                            {
                                println!("OK: {} ({})", roll, root.display());
                            }
                            Ok(outcome) => {
                                let msg = format!(
                                    "FALLO: {roll} en {} — missing:{} mismatch:{} extra:{}",
                                    root.display(),
                                    outcome.missing,
                                    outcome.mismatch,
                                    outcome.extra
                                );
                                verify_errors.push(msg.clone());
                                println!("{msg}");
                            }
                            Err(e) => {
                                let msg = format!("FALLO: {roll} en {} — {e}", root.display());
                                verify_errors.push(msg.clone());
                                println!("{msg}");
                            }
                        }
                    }
                }
            }
            println!("{}", release_check::GATE_DISCLAIMER);
            if verify_errors.is_empty() {
                println!("Verificación completa: todos los rolls re-hash OK en todos los roots.");
                ExitCode::SUCCESS
            } else {
                println!("FALLO: {} errores de verificación", verify_errors.len());
                ExitCode::from(1)
            }
        }
        WorkflowCommand::TranscribeSound {
            paths,
            date,
            episode_block,
            day,
            unit,
            language,
            model,
            whisper_bin,
            force,
            download_model,
        } => {
            if let Some(name) = &download_model {
                match transcribe::download_whisper_model(name, &transcribe::default_models_dir()) {
                    Ok(dest) => println!("modelo descargado: {}", dest.display()),
                    Err(err) => return fail(err),
                }
                if paths.root.is_none() {
                    return ExitCode::SUCCESS;
                }
            }
            let (Some(root), Some(date), Some(episode_block), Some(day), Some(unit)) =
                (paths.root.clone(), date, episode_block, day, unit)
            else {
                return fail("--root, --date, --episode-block, --day y --unit son obligatorios");
            };
            let shootday = match workflow::shootday_slug(&date, &episode_block, &day, &unit) {
                Ok(slug) => slug,
                Err(err) => return fail(err),
            };
            let req = transcribe::TranscribeRequest {
                root: PathBuf::from(root),
                root2: paths.root2.filter(|r| !r.is_empty()).map(PathBuf::from),
                shootday,
                language,
                whisper_bin,
                whisper_bin_env: std::env::var("ONSET_WHISPER_BIN").ok(),
                model,
                model_env: std::env::var("ONSET_WHISPER_MODEL").ok(),
                models_dir: transcribe::default_models_dir(),
                force,
                source: paths.source.clone(),
                volumes_dir: PathBuf::from("/Volumes"),
                layout: project::Project::load(&project::project_path()).layout,
            };
            match transcribe::run_transcribe_sound(&req, transcribe::extract_wav16k) {
                Ok(outcome) => {
                    println!("Transcripcion OK");
                    println!("shootday: {}", outcome.canonical);
                    println!(
                        "{}",
                        onset_offload::strings::trf(
                            "engine.transcribe_summary",
                            &[
                                ("done", &outcome.done.to_string()),
                                ("existing", &(outcome.total - outcome.done).to_string()),
                            ]
                        )
                    );
                    println!("report: {}", outcome.report.display());
                    ExitCode::SUCCESS
                }
                Err(err) => fail(err),
            }
        }
    }
}

fn offload_main(command: OffloadCommand) -> ExitCode {
    match command {
        OffloadCommand::Newday {
            root,
            date,
            episode_block,
            day,
            unit,
            dry_run,
        } => {
            let project = project::Project::load(&project::project_path());
            match offload::newday(
                &project.layout,
                &project.cameras,
                &PathBuf::from(root),
                &date,
                &episode_block,
                &day,
                &unit,
                dry_run,
            ) {
                Ok(slug) => {
                    println!(
                        "{}",
                        onset_offload::strings::trf("engine.day_line", &[("slug", &slug)])
                    );
                    if !dry_run {
                        println!("{}", onset_offload::strings::tr("engine.day_created"));
                    }
                    ExitCode::SUCCESS
                }
                Err(err) => fail(err),
            }
        }
        OffloadCommand::Ingest {
            root,
            root2,
            shootday,
            camera,
            roll,
            source,
            layout,
            media_kind,
            dry_run,
            overwrite,
            parallel_destinations,
            verify_source,
            no_resume,
        } => {
            let request = offload::IngestRequest {
                root: PathBuf::from(root),
                root2: root2.map(PathBuf::from),
                shootday,
                camera,
                roll,
                source: PathBuf::from(source),
                layout,
                media_kind,
                dry_run,
                overwrite,
                parallel_destinations,
                verify_source,
                no_resume,
                project: project::Project::load(&project::project_path()),
            };
            match offload::ingest(&request) {
                Ok(summary) => {
                    if request.dry_run {
                        return ExitCode::SUCCESS;
                    }
                    println!("\n--- RESUMEN ---");
                    println!("mode   : {}", summary.mode);
                    println!("copied : {}", summary.copied);
                    println!("skipped: {}", summary.skipped);
                    println!("failed : {}", summary.failed);
                    println!(
                        "total_bytes: {} ({:.2} GB)",
                        summary.total_bytes,
                        summary.total_bytes as f64 / 1e9
                    );
                    for manifest in &summary.manifests {
                        println!("manifest: {}", manifest.display());
                    }
                    if summary.failed > 0 {
                        println!(
                            "\n{}",
                            onset_offload::strings::tr("engine.release_fail_banner")
                        );
                        return ExitCode::from(2);
                    }
                    ExitCode::SUCCESS
                }
                Err(err) => fail(err),
            }
        }
        OffloadCommand::Verify {
            root,
            shootday,
            camera: _,
            roll,
            layout: _,
            media_kind,
        } => match offload::verify(
            &project::Project::load(&project::project_path()).layout,
            &PathBuf::from(root),
            &shootday,
            &roll,
            &media_kind,
        ) {
            Ok(outcome) => {
                println!(
                    "\nOK: {}  MISSING: {}  MISMATCH: {}  EXTRA: {}",
                    outcome.ok, outcome.missing, outcome.mismatch, outcome.extra
                );
                if outcome.missing > 0 || outcome.mismatch > 0 || outcome.extra > 0 {
                    ExitCode::from(2)
                } else {
                    ExitCode::SUCCESS
                }
            }
            Err(err) => fail(err),
        },
        OffloadCommand::Restore {
            source_root,
            dest_root,
            shootday,
            roll,
            layout,
            media_kind,
            overwrite,
        } => {
            let request = offload::RestoreRequest {
                source_root: PathBuf::from(source_root),
                dest_root: PathBuf::from(dest_root),
                shootday,
                roll,
                layout,
                media_kind,
                overwrite,
                project: project::Project::load(&project::project_path()),
            };
            match offload::restore(&request) {
                Ok(summary) => {
                    println!("\n--- RESTORE ---");
                    println!("copied : {}", summary.copied);
                    println!("skipped: {}", summary.skipped);
                    println!(
                        "total_bytes: {} ({:.2} GB)",
                        summary.total_bytes,
                        summary.total_bytes as f64 / 1e9
                    );
                    println!(
                        "source OK: {}  MISSING: {}  MISMATCH: {}  EXTRA: {}",
                        summary.source_verify.ok,
                        summary.source_verify.missing,
                        summary.source_verify.mismatch,
                        summary.source_verify.extra
                    );
                    println!(
                        "dest OK: {}  MISSING: {}  MISMATCH: {}  EXTRA: {}",
                        summary.dest_verify.ok,
                        summary.dest_verify.missing,
                        summary.dest_verify.mismatch,
                        summary.dest_verify.extra
                    );
                    ExitCode::SUCCESS
                }
                Err(err) => fail(err),
            }
        }
    }
}

fn project_main(command: ProjectCommand) -> ExitCode {
    let path = project::project_path();
    match command {
        ProjectCommand::Path => {
            println!("{}", path.display());
            ExitCode::SUCCESS
        }
        ProjectCommand::Show => {
            println!("path: {}", path.display());
            println!("{}", project::Project::load(&path).to_json_string());
            ExitCode::SUCCESS
        }
        ProjectCommand::Init { force } => {
            if path.exists() && !force {
                return fail(format!(
                    "ya existe un perfil en {}; usa --force para sobrescribirlo",
                    path.display()
                ));
            }
            match project::Project::default().save(&path) {
                Ok(()) => {
                    println!("perfil escrito en {}", path.display());
                    ExitCode::SUCCESS
                }
                Err(err) => fail(err),
            }
        }
    }
}

fn ascmhl_main(command: AscmhlCommand) -> ExitCode {
    match command {
        AscmhlCommand::Create {
            roll_dir,
            roll,
            output,
            force,
            author,
            location,
            comment,
        } => {
            match ascmhl::create(
                &PathBuf::from(roll_dir),
                &roll,
                output.map(PathBuf::from).as_deref(),
                force,
                Some(&author),
                location.as_deref(),
                comment.as_deref(),
            ) {
                Ok(result) => {
                    println!("ASC MHL OK");
                    println!("roll_dir: {}", result.roll_dir.display());
                    println!("mhl: {}", result.mhl.display());
                    println!("files: {}", result.files);
                    println!("bytes: {}", result.bytes);
                    ExitCode::SUCCESS
                }
                Err(err) => fail(err),
            }
        }
        AscmhlCommand::Verify {
            roll_dir,
            roll,
            mhl,
        } => {
            match ascmhl::verify(
                &PathBuf::from(roll_dir),
                &roll,
                mhl.map(PathBuf::from).as_deref(),
            ) {
                Ok(result) => {
                    println!("ASC MHL VERIFY");
                    println!("roll_dir: {}", result.roll_dir.display());
                    println!("mhl: {}", result.mhl.display());
                    println!(
                        "OK: {}  MISSING: {}  MISMATCH: {}  SIZE_MISMATCH: {}  EXTRA: {}",
                        result.ok,
                        result.missing,
                        result.mismatch,
                        result.size_mismatch,
                        result.extra
                    );
                    if !result.extra_paths.is_empty() {
                        println!("extra_sample: {}", result.extra_paths.join(", "));
                    }
                    if result.clean() {
                        ExitCode::SUCCESS
                    } else {
                        ExitCode::from(1)
                    }
                }
                Err(err) => fail(err),
            }
        }
    }
}

fn proxy_main(args: ProxyArgs) -> ExitCode {
    let proj = project::Project::load(&project::project_path());
    let request = proxy::ProxyRequest {
        root: PathBuf::from(args.root),
        shootday: args.shootday,
        camera: args.camera,
        roll: args.roll,
        source: args.source.map(PathBuf::from),
        profile: args.profile,
        fps: args.fps,
        force: args.force,
        limit: args.limit,
        layout: proj.layout,
        dailies: proj.dailies,
    };
    match proxy::build_proxies(&request) {
        Ok(result) => {
            // A clip that could not be read or encoded no longer aborts the
            // roll (the others still get proxies), but the job must not look
            // green: exit non-zero and point at the manifest's error rows.
            let failed: usize = result.results.iter().map(|r| r.count - r.ok).sum();
            println!(
                "{}",
                if failed == 0 {
                    "Proxy OK"
                } else {
                    "Proxy con errores"
                }
            );
            println!("source: {}", result.source.display());
            println!("clips: {}", result.files);
            for item in &result.results {
                println!("{}_output: {}", item.profile, item.output.display());
                println!("{}_manifest: {}", item.profile, item.manifest.display());
                println!("{}_ok: {}/{}", item.profile, item.ok, item.count);
            }
            if failed == 0 {
                ExitCode::SUCCESS
            } else {
                eprintln!(
                    "ERROR: {failed} clip(s) sin proxy; el motivo está en la columna status del manifest"
                );
                ExitCode::FAILURE
            }
        }
        Err(err) => fail(err),
    }
}

fn report_main(args: ReportArgs) -> ExitCode {
    let request = report::ReportRequest {
        source: PathBuf::from(args.source),
        output: args.output.map(PathBuf::from),
        root: args.root.map(PathBuf::from),
        shootday: args.shootday,
        camera: args.camera,
        roll: args.roll,
        project: args.project,
        pdf: args.pdf,
        no_thumbnails: args.no_thumbnails,
        force: args.force,
        limit: args.limit,
        expected_width: args.expected_width,
        expected_height: args.expected_height,
        expected_fps: Some(args.expected_fps),
        layout: project::Project::load(&project::project_path()).layout,
        no_color_metadata: args.no_color_metadata,
        color: Some(project::Project::load(&project::project_path()).color),
    };
    match report::build_report(&request) {
        Ok(result) => {
            println!("Report OK");
            println!("clips: {}", result.media_count);
            println!(
                "duration: {}",
                result.summary["totalDurationText"].as_str().unwrap_or("-")
            );
            println!("size_gb: {}", result.summary["totalSizeGB"]);
            println!("html: {}", result.html.display());
            println!("data: {}", result.data.display());
            println!("resolve_csv: {}", result.resolve_csv.display());
            println!("resolve_ale: {}", result.resolve_ale.display());
            println!("alias_map: {}", result.alias_map.display());
            println!("resolve_xml: {}", result.resolve_xml.display());
            for amf in &result.amf_paths {
                println!("amf: {}", amf.display());
            }
            println!("manifest: {}", result.manifest.display());
            if let Some(pdf) = result.pdf {
                println!("pdf: {}", pdf.display());
            }
            ExitCode::SUCCESS
        }
        Err(err) => fail(err),
    }
}

fn report_apply_review_main(args: ApplyReviewArgs) -> ExitCode {
    match report::apply_review(&PathBuf::from(args.report_dir)) {
        Ok(()) => {
            println!("Report actualizado con la revision");
            ExitCode::SUCCESS
        }
        Err(err) => fail(err),
    }
}

fn main() -> ExitCode {
    // Record any panic to the diagnostics log so a field crash leaves a trail.
    onset_offload::diagnostics::install_panic_logger();
    // Resolve the console language once (ONSET_LANG env, else config "lang",
    // else Spanish). Package ARTIFACTS (workflow_log.md, manifests) stay in
    // Spanish regardless — they are parsed contracts, not console output.
    onset_offload::strings::init_lang(&onset_offload::server::config::load_config());
    let cli = Cli::parse();
    let command = match cli.command {
        Some(command) => command,
        // No subcommand: the packaged .app launches `onset-offload` with no args, so open
        // the native window. This lets CFBundleExecutable be the signed Mach-O
        // binary directly (notarization needs a Mach-O main executable, not a
        // shell launcher).
        #[cfg(feature = "gui")]
        None => Command::App(AppArgs {
            host: "127.0.0.1".to_string(),
            port: 8765,
        }),
        #[cfg(not(feature = "gui"))]
        None => return fail(onset_offload::strings::tr("engine.missing_subcommand")),
    };
    match command {
        Command::Workflow { command } => workflow_main(command),
        Command::Offload { command } => offload_main(command),
        Command::Ascmhl { command } => ascmhl_main(command),
        Command::Proxy(args) => proxy_main(args),
        Command::Report { command } => match command {
            ReportCommand::Generate(args) => report_main(args),
            ReportCommand::ApplyReview(args) => report_apply_review_main(args),
        },
        Command::Project { command } => project_main(command),
        #[cfg(feature = "gui")]
        Command::App(args) => {
            #[cfg(windows)]
            detach_console_if_double_clicked();
            match onset_offload::gui::run_app(&args.host, args.port) {
                Ok(()) => ExitCode::SUCCESS,
                Err(err) => fail(err),
            }
        }
    }
}

/// Windows + gui: al abrir la app por doble clic, Explorer nos crea una
/// consola propia que quedaría flotando detrás de la ventana. Si somos el
/// ÚNICO proceso adherido a esa consola (doble clic; desde una shell hay
/// ≥2 y no tocamos nada), la soltamos. Declaración extern directa a
/// kernel32 — cero dependencias nuevas (mismo patrón que
/// workflow::dir_free_bytes).
#[cfg(all(windows, feature = "gui"))]
fn detach_console_if_double_clicked() {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetConsoleProcessList(lp_process_list: *mut u32, dw_process_count: u32) -> u32;
        fn FreeConsole() -> i32;
    }
    let mut pids = [0u32; 2];
    unsafe {
        if GetConsoleProcessList(pids.as_mut_ptr(), pids.len() as u32) == 1 {
            FreeConsole();
        }
    }
}
