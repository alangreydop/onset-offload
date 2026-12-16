//! `onset-offload project` CLI — author/inspect the per-project profile from the
//! terminal (so the cornerstone is usable without the GUI wizard). Driven through
//! the real binary with ONSET_PROJECT pointed at a temp file.
use std::path::Path;
use std::process::Command;

fn run(bin: &str, project_json: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new(bin)
        .args(["project"])
        .args(args)
        .env("ONSET_PROJECT", project_json)
        .output()
        .expect("spawn onset-offload project");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.success(), text)
}

#[test]
fn project_cli_init_show_and_refuses_overwrite() {
    let bin = env!("CARGO_BIN_EXE_onset-offload");
    let tmp = tempfile::tempdir().unwrap();
    let profile = tmp.path().join("project.json");

    // path: prints the resolved location.
    let (ok, out) = run(bin, &profile, &["path"]);
    assert!(ok, "path failed: {out}");
    assert!(out.contains("project.json"), "path output: {out}");

    // init: writes the seed profile.
    let (ok, out) = run(bin, &profile, &["init"]);
    assert!(ok, "init failed: {out}");
    assert!(profile.exists(), "init did not write the profile");
    let written = std::fs::read_to_string(&profile).unwrap();
    assert!(written.contains("proyecto"), "seed slug missing: {written}");

    // show: prints the active profile (the seed slug).
    let (ok, out) = run(bin, &profile, &["show"]);
    assert!(ok, "show failed: {out}");
    assert!(out.contains("proyecto"), "show output: {out}");

    // init again without --force: refuses, leaves the file untouched.
    std::fs::write(&profile, r#"{"slug":"my_film"}"#).unwrap();
    let (ok, _out) = run(bin, &profile, &["init"]);
    assert!(!ok, "second init without --force must refuse");
    assert!(
        std::fs::read_to_string(&profile)
            .unwrap()
            .contains("my_film"),
        "init clobbered the profile"
    );

    // init --force: overwrites back to the seed.
    let (ok, out) = run(bin, &profile, &["init", "--force"]);
    assert!(ok, "init --force failed: {out}");
    assert!(std::fs::read_to_string(&profile)
        .unwrap()
        .contains("proyecto"));
}
