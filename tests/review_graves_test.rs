//! Regression tests for the serious findings of the December 2026 review.
//! They drive the real binary; see docs/decisions/0002-serious-review-fixes.md.
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::SystemTime;

const DAY: &str = "20260612_EP101_Day02_MU";

struct Env {
    tmp: tempfile::TempDir,
}

impl Env {
    fn new() -> Self {
        Env {
            tmp: tempfile::tempdir().unwrap(),
        }
    }
    fn dir(&self, name: &str) -> PathBuf {
        let dir = self.tmp.path().join(name);
        fs::create_dir_all(&dir).unwrap();
        dir
    }
    fn command(&self, program: &str) -> Command {
        let mut cmd = Command::new(program);
        cmd.env("ONSET_DATA_DIR", self.tmp.path().join("data"));
        cmd
    }
    fn run(&self, args: &[&str]) -> Output {
        self.command(env!("CARGO_BIN_EXE_onset-offload"))
            .args(args)
            .output()
            .unwrap()
    }
    /// A sound intake: the same copy path as camera, without ffmpeg. `change`
    /// replaces the value of some flags, or adds them.
    fn intake(&self, source: &Path, root: &Path, change: &[(&str, &str)]) -> Output {
        let mut flags = vec![
            ("--source", source.to_str().unwrap()),
            ("--root", root.to_str().unwrap()),
            ("--date", "2026-06-12"),
            ("--episode-block", "EP101"),
            ("--day", "Day02"),
            ("--unit", "MU"),
            ("--media-kind", "sound"),
            ("--camera", "SOUND"),
            ("--roll", "S001"),
        ];
        for (flag, value) in change {
            match flags.iter_mut().find(|(name, _)| name == flag) {
                Some(slot) => slot.1 = value,
                None => flags.push((flag, value)),
            }
        }
        let mut args = vec!["workflow", "card-intake", "--copy-plan-b", "--asc-mhl"];
        args.extend(flags.iter().flat_map(|(flag, value)| [*flag, *value]));
        self.run(&args)
    }
    fn ingest_args<'a>(source: &'a Path, root: &'a Path) -> Vec<&'a str> {
        vec![
            "offload",
            "ingest",
            "--source",
            source.to_str().unwrap(),
            "--root",
            root.to_str().unwrap(),
            "--shootday",
            DAY,
            "--media-kind",
            "sound",
            "--camera",
            "SOUND",
            "--roll",
            "S001",
        ]
    }
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// Every path under `dir` with its modification time.
fn listing(dir: &Path) -> Vec<(PathBuf, SystemTime)> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(path) = pending.pop() {
        let meta = fs::symlink_metadata(&path).unwrap();
        if meta.is_dir() {
            pending.extend(fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
        }
        found.push((path, meta.modified().unwrap()));
    }
    found.sort();
    found
}

fn roll_dir(root: &Path) -> PathBuf {
    root.join("01_PRODUCTION")
        .join(DAY)
        .join("Sound_Media")
        .join("S001")
}

// --- 6. never write to the card ---------------------------------------------

#[test]
fn a_destination_on_the_card_is_refused_before_any_write() {
    let env = Env::new();
    let card = env.dir("CARD");
    let clips = env.dir("CARD/DCIM/100MEDIA");
    fs::write(clips.join("DJI_0001.WAV"), b"clip").unwrap();
    let other = env.dir("CARD/OTHER");
    let safe = env.dir("safe");
    let dcim = card.join("DCIM");
    let before = listing(&card);

    for (source, root) in [(&dcim, &card), (&card, &card), (&dcim, &other)] {
        let case = format!("{} -> {}", source.display(), root.display());
        let out = env.intake(source, root, &[]);
        assert!(!out.status.success(), "{case}\n{}", text(&out));
        assert_eq!(listing(&card), before, "card-intake wrote: {case}");

        let out = env.intake(source, &safe, &[("--root2", root.to_str().unwrap())]);
        assert!(!out.status.success(), "{case} as backup\n{}", text(&out));
        assert_eq!(listing(&card), before, "the backup wrote: {case}");

        let out = env.run(&Env::ingest_args(source, root));
        assert!(!out.status.success(), "{case}\n{}", text(&out));
        assert_eq!(listing(&card), before, "offload ingest wrote: {case}");
    }
    assert_eq!(listing(&safe).len(), 1, "the good disk was left half done");
}

// --- 7. a full disk does not block the next try -------------------------------

#[cfg(unix)]
#[test]
fn after_a_write_error_mid_file_the_next_try_works() {
    let env = Env::new();
    let card = env.dir("card");
    let data: Vec<u8> = (0..100 * 1024 * 1024u32).map(|i| (i % 251) as u8).collect();
    fs::write(card.join("BIG.WAV"), &data).unwrap();
    let root = env.dir("dest");
    let args = Env::ingest_args(&card, &root);

    // A file size limit stands in for the full disk: past the first 32 MiB
    // checkpoint, before the end of the file.
    let full = env
        .command("/bin/sh")
        .args(["-c", "trap '' XFSZ; ulimit -f 81920; exec \"$0\" \"$@\""])
        .arg(env!("CARGO_BIN_EXE_onset-offload"))
        .args(&args)
        .output()
        .unwrap();
    assert!(!full.status.success(), "{}", text(&full));
    let left: Vec<_> = fs::read_dir(roll_dir(&root))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.contains("BIG"))
        .collect();
    assert_eq!(left, Vec::<String>::new());

    let retry = env.run(&args);
    assert!(retry.status.success(), "{}", text(&retry));
    assert!(fs::read(roll_dir(&root).join("BIG.WAV")).unwrap() == data);
}

// --- 11. accents on HFS+ ------------------------------------------------------

/// HFS+ splits accents when it stores a name. APFS keeps the spelling it is
/// given, so a file created split looks the same as one on an HFS+ disk.
#[cfg(target_os = "macos")]
#[test]
fn a_name_stored_with_split_accents_is_the_same_file() {
    let env = Env::new();
    let card = env.dir("card");
    fs::write(card.join("Tom\u{e1}s_01.WAV"), b"take").unwrap();
    let root = env.dir("dest");
    let out = env.intake(&card, &root, &[]);
    assert!(out.status.success(), "{}", text(&out));

    let roll = roll_dir(&root);
    fs::remove_file(roll.join("Tom\u{e1}s_01.WAV")).unwrap();
    fs::write(roll.join("Toma\u{301}s_01.WAV"), b"take").unwrap();
    let stored = fs::read_dir(&roll)
        .unwrap()
        .any(|e| e.unwrap().file_name() == "Toma\u{301}s_01.WAV");
    assert!(stored, "this disk does not keep the split spelling");

    let (dir, root) = (roll.to_str().unwrap(), root.to_str().unwrap());
    let mhl = env.run(&["ascmhl", "verify", "--roll-dir", dir, "--roll", "S001"]);
    assert!(mhl.status.success(), "{}", text(&mhl));
    let verify = [
        "offload",
        "verify",
        "--root",
        root,
        "--shootday",
        DAY,
        "--camera",
        "SOUND",
        "--roll",
        "S001",
        "--media-kind",
        "sound",
    ];
    let checked = env.run(&verify);
    assert!(checked.status.success(), "{}", text(&checked));

    // A file that nobody listed still counts.
    fs::write(roll.join("Otra\u{301}.WAV"), b"stray").unwrap();
    assert!(!env.run(&verify).status.success());
}

// --- 12. names that climb out of the folder -------------------------------------

#[test]
fn a_name_that_leaves_its_folder_is_refused_before_any_write() {
    let env = Env::new();
    let card = env.dir("card");
    fs::write(card.join("T01.WAV"), b"take").unwrap();
    let root = env.dir("a/b/c/root");
    let before = listing(env.tmp.path());

    for (flag, value) in [
        ("--unit", "../../ESCAPED"),
        ("--day", "../ESCAPED"),
        ("--episode-block", "x/../../ESCAPED"),
        ("--roll", "../../../../ESCAPED"),
        ("--roll", ".."),
        ("--roll", "a\\b"),
        ("--roll", ""),
        ("--camera", "../../ESCAPED"),
    ] {
        for kind in ["sound", "camera"] {
            let out = env.intake(&card, &root, &[(flag, value), ("--media-kind", kind)]);
            assert!(!out.status.success(), "{flag} {value}\n{}", text(&out));
            let after: Vec<_> = listing(env.tmp.path());
            assert_eq!(after, before, "{flag} {value} wrote something");
        }
    }
    let root_arg = root.to_str().unwrap();
    let mut ingest = Env::ingest_args(&card, &root);
    let day = ingest.iter().position(|a| *a == DAY).unwrap();
    ingest[day] = "../../ESCAPED";
    assert!(!env.run(&ingest).status.success());
    assert_eq!(
        listing(env.tmp.path()),
        before,
        "--shootday escaped {root_arg}"
    );
}
