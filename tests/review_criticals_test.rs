//! Regression tests for the critical findings of the December 2026 review.
//! They drive the real binary; see docs/decisions/0001-critical-review-fixes.md.
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use onset_offload::project::LayoutSpec;
use onset_offload::{release_check, undo};

const DAY: &str = "20260612_EP101_Day02_MU";
const NEXT_DAY: &str = "20260613_EP101_Day02_MU";

struct Env {
    tmp: tempfile::TempDir,
}

impl Env {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir_all(tmp.path().join("dest")).unwrap();
        Env { tmp }
    }
    fn data(&self) -> PathBuf {
        self.tmp.path().join("data")
    }
    fn dest(&self) -> PathBuf {
        self.tmp.path().join("dest")
    }
    fn card(&self, name: &str) -> PathBuf {
        let card = self.tmp.path().join(name);
        fs::create_dir_all(&card).unwrap();
        fs::write(card.join(format!("{name}.WAV")), name.as_bytes()).unwrap();
        card
    }
    /// `snapshot`: run it as the app's job runner does, with that job's claim.
    fn run(&self, args: &[&str], snapshot: Option<&Path>) -> Output {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_onset-offload"));
        cmd.args(args).env("ONSET_DATA_DIR", self.data());
        if let Some(path) = snapshot {
            cmd.arg("--job-claim").arg(undo::claim_path(path));
        }
        cmd.output().unwrap()
    }
    /// A sound intake: the same copy path as camera, without ffmpeg.
    fn intake(&self, card: &Path, roll: &str, snapshot: Option<&Path>) -> Output {
        let dest = self.dest();
        self.run(
            &[
                "workflow",
                "card-intake",
                "--source",
                card.to_str().unwrap(),
                "--root",
                dest.to_str().unwrap(),
                "--date",
                "2026-06-12",
                "--episode-block",
                "EP101",
                "--day",
                "Day02",
                "--unit",
                "MU",
                "--media-kind",
                "sound",
                "--camera",
                "SOUND",
                "--roll",
                roll,
                "--copy-plan-b",
                "--asc-mhl",
            ],
            snapshot,
        )
    }
    /// What the job runner does before it starts an intake.
    fn snapshot(&self, job: &str) -> PathBuf {
        let path = self
            .data()
            .join("jobs")
            .join(job)
            .join(undo::SNAPSHOT_FILENAME);
        let scopes = undo::intake_scopes(&[self.dest()], DAY, &LayoutSpec::default());
        undo::save_snapshot(&undo::take_snapshot(job, &scopes), &path).unwrap();
        path
    }
    fn undo(&self, snapshot: &Path, extra: &[&str]) -> Output {
        let mut args = vec![
            "workflow",
            "undo-ingest",
            "--snapshot",
            snapshot.to_str().unwrap(),
        ];
        args.extend(extra);
        self.run(&args, None)
    }
    fn roll(&self, roll: &str) -> PathBuf {
        self.dest()
            .join("01_PRODUCTION")
            .join(DAY)
            .join("Sound_Media")
            .join(roll)
    }
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// The copy was whole, but the intake was stopped just before its last step.
fn stopped_at_the_end(snapshot: &Path) {
    let mut seen = false;
    undo::update_claim(&undo::claim_path(snapshot), |claim| {
        seen = claim.completed;
        claim.completed = false;
    })
    .unwrap();
    assert!(seen, "the intake did not record its end");
}

// --- 1. undo ---------------------------------------------------------------

#[test]
fn undo_keeps_another_roll_copied_right_after_the_stop() {
    let env = Env::new();
    let snap = env.snapshot("job-b");
    assert!(env
        .intake(&env.card("BBB"), "S002", Some(&snap))
        .status
        .success());
    stopped_at_the_end(&snap);
    undo::mark_settled(&snap, "cancelled").unwrap();
    let other = env.intake(&env.card("AAA"), "S001", None);
    assert!(other.status.success(), "{}", text(&other));

    let out = env.undo(&snap, &[]);

    assert!(out.status.success(), "{}", text(&out));
    assert!(env.roll("S001").join("AAA.WAV").exists(), "{}", text(&out));
    assert!(!env.roll("S002").exists(), "its own roll is gone");
    let dit = env
        .dest()
        .join("01_PRODUCTION")
        .join(DAY)
        .join("Reports/DIT");
    let manifests = fs::read_dir(&dit)
        .unwrap()
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("ingest_manifest_")
        })
        .count();
    assert_eq!(manifests, 1, "the other roll keeps its manifest");
    assert!(dit.join("checksums/S001_checksum_md5.txt").exists());
    assert!(!dit.join("checksums/S002_checksum_md5.txt").exists());
}

#[test]
fn undo_assume_ended_keeps_everything_copied_later() {
    let env = Env::new();
    let snap = env.snapshot("job-b");
    assert!(env
        .intake(&env.card("BBB"), "S002", Some(&snap))
        .status
        .success());
    stopped_at_the_end(&snap);
    assert!(env.intake(&env.card("AAA"), "S001", None).status.success());

    let out = env.undo(&snap, &["--assume-ended"]);

    assert!(env.roll("S001").join("AAA.WAV").exists(), "{}", text(&out));
    assert!(!env.roll("S002").exists());
}

#[test]
fn undo_refuses_when_a_later_copy_used_the_same_roll() {
    let env = Env::new();
    let card = env.card("BBB");
    for extra in [&[][..], &["--assume-ended"][..]] {
        let snap = env.snapshot(&format!("job-old-{}", extra.len()));
        assert!(env.intake(&card, "S002", Some(&snap)).status.success());
        stopped_at_the_end(&snap);
        if extra.is_empty() {
            undo::mark_settled(&snap, "cancelled").unwrap();
        }
        // The retry skips the files already there: they keep their old time.
        assert!(env.intake(&card, "S002", None).status.success());

        let out = env.undo(&snap, extra);

        assert!(!out.status.success(), "must refuse: {}", text(&out));
        assert!(env.roll("S002").join("BBB.WAV").exists());
        fs::remove_dir_all(env.dest().join("01_PRODUCTION")).unwrap();
        fs::remove_dir_all(env.dest().join("09_REPORTS")).unwrap();
    }
}

#[test]
fn undo_refuses_a_copy_that_finished_after_the_app_died() {
    let env = Env::new();
    let snap = env.snapshot("job-b");
    assert!(env
        .intake(&env.card("BBB"), "S002", Some(&snap))
        .status
        .success());

    let out = env.undo(&snap, &["--assume-ended"]);

    assert!(!out.status.success(), "{}", text(&out));
    assert!(env.roll("S002").join("BBB.WAV").exists());
}

#[test]
fn undo_refuses_files_of_a_job_that_never_said_which_roll_was_its_own() {
    let env = Env::new();
    let snap = env.snapshot("job-old-version");
    assert!(env.intake(&env.card("AAA"), "S001", None).status.success());
    undo::mark_settled(&snap, "cancelled").unwrap();

    let out = env.undo(&snap, &[]);

    assert!(!out.status.success(), "{}", text(&out));
    assert!(env.roll("S001").join("AAA.WAV").exists());
}

// --- 2. release-verify -----------------------------------------------------

/// A sealed camera roll `roll` in the folder of `slug`, on one root.
fn sealed_roll(root: &Path, slug: &str, roll: &str) -> PathBuf {
    let dir = root
        .join("01_PRODUCTION")
        .join(slug)
        .join("Camera_Media")
        .join(roll);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("CLIP.MXF"), b"original bytes").unwrap();
    onset_offload::ascmhl::create(&dir, roll, None, false, None, None, None).unwrap();
    dir
}

#[test]
fn rehash_reads_every_roll_whatever_its_name_or_date() {
    let layout = LayoutSpec::default();
    for (slug, roll, asked) in [
        (DAY, "DRONE", DAY),
        (DAY, "B_CAM_A0001", DAY),
        (DAY, "B_CAM_A001", NEXT_DAY),
        (NEXT_DAY, "B_CAM_A001", DAY),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let roots = [tmp.path().join("p"), tmp.path().join("b")];
        for root in &roots {
            sealed_roll(root, slug, roll);
        }
        let clean = release_check::rehash_day(&layout, &roots, asked, &mut |_| ());
        assert_eq!((clean.ok, clean.errors.len()), (2, 0), "{roll} {asked}");

        // Same size, one byte changed, on the backup only.
        let clip = roots[1]
            .join("01_PRODUCTION")
            .join(slug)
            .join("Camera_Media")
            .join(roll)
            .join("CLIP.MXF");
        fs::write(clip, b"0riginal bytes").unwrap();
        let damaged = release_check::rehash_day(&layout, &roots, asked, &mut |_| ());
        assert_eq!((damaged.ok, damaged.errors.len()), (1, 1), "{roll} {asked}");
    }
}

#[test]
fn rehash_of_nothing_or_of_a_roll_missing_on_one_root_is_a_failure() {
    let layout = LayoutSpec::default();
    let tmp = tempfile::tempdir().unwrap();
    let roots = [tmp.path().join("p"), tmp.path().join("b")];
    assert!(
        !release_check::rehash_day(&layout, &roots, DAY, &mut |_| ())
            .errors
            .is_empty()
    );
    sealed_roll(&roots[0], DAY, "B_CAM_A001");
    assert!(
        !release_check::rehash_day(&layout, &roots, DAY, &mut |_| ())
            .errors
            .is_empty()
    );
}

// --- 3. release gate -------------------------------------------------------

#[test]
fn a_card_counts_as_copied_only_when_every_disc_holds_all_of_it() {
    let layout = LayoutSpec::default();
    let tmp = tempfile::tempdir().unwrap();
    let roots = [tmp.path().join("p"), tmp.path().join("b")];
    let card = tmp.path().join("card");
    fs::create_dir_all(&card).unwrap();
    let covered = |roll: &str| {
        let card = release_check::Card {
            source: &card,
            roll,
            media_kind: "camera",
        };
        release_check::find_card_copy(&layout, &roots, DAY, &card).is_ok()
    };
    assert!(!covered("auto"), "an empty card proves nothing");
    fs::write(card.join("CLIP.MXF"), b"original bytes").unwrap();
    assert!(!covered("auto"), "nothing copied");
    sealed_roll(&roots[0], DAY, "B_CAM_A001");
    assert!(!covered("auto"), "only one destination");
    sealed_roll(&roots[1], DAY, "B_CAM_A001");
    assert!(covered("auto"));
    assert!(covered("B_CAM_A001"));
    assert!(!covered("B_CAM_A002"), "another roll does not count");
    fs::write(card.join("CLIP.MXF"), b"a newer take..").unwrap();
    assert!(!covered("auto"), "same name and size, another clip");
    fs::write(card.join("CLIP.MXF"), b"original bytes").unwrap();
    fs::write(card.join("CLIP2.MXF"), b"not copied").unwrap();
    assert!(!covered("auto"), "one file is missing");
}

// --- 4 and 5. MHL and unreadable folders -----------------------------------

#[test]
fn mhl_covers_hidden_files_and_keeps_a_standard_md5() {
    let tmp = tempfile::tempdir().unwrap();
    let roll = tmp.path().join("B_CAM_A001");
    fs::create_dir_all(roll.join(".camera_meta")).unwrap();
    fs::write(roll.join("CLIP.MXF"), b"abc").unwrap();
    fs::write(roll.join(".camera_meta").join("rig.xml"), b"rig").unwrap();
    fs::write(roll.join(".DS_Store"), b"system junk").unwrap();
    let made =
        onset_offload::ascmhl::create(&roll, "B_CAM_A001", None, false, None, None, None).unwrap();
    assert_eq!(made.files, 2, "clip and hidden metadata, not system junk");
    let xml = fs::read_to_string(&made.mhl).unwrap();
    assert!(
        xml.contains("900150983cd24fb0d6963f7d28e17f72"),
        "MD5 of 'abc' as published in RFC 1321"
    );

    fs::write(roll.join(".camera_meta").join("rig.xml"), b"gir").unwrap();
    let check = onset_offload::ascmhl::verify(&roll, "B_CAM_A001", None).unwrap();
    assert_eq!(check.mismatch, 1);
}

#[cfg(unix)]
#[test]
fn a_symlink_in_the_roll_is_an_error_for_both_verifiers() {
    let env = Env::new();
    assert!(env.intake(&env.card("AAA"), "S001", None).status.success());
    let roll = env.roll("S001");
    fs::write(roll.join("ROGUE.WAV"), b"not from the card").unwrap();
    std::os::unix::fs::symlink("/tmp", roll.join("link")).unwrap();

    assert!(onset_offload::ascmhl::verify(&roll, "S001", None).is_err());
    assert!(onset_offload::offload::verify(
        &LayoutSpec::default(),
        &env.dest(),
        DAY,
        "S001",
        "sound"
    )
    .is_err());
}
