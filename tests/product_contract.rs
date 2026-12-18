//! Keep the installed command surface identical across distributions.
use std::process::Command;

fn commands(args: &[&str]) -> Vec<String> {
    let dir = tempfile::tempdir().unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_onset-offload"))
        .env("ONSET_DATA_DIR", dir.path())
        .env_remove("ONSET_CONFIG")
        .args(args)
        .arg("--help")
        .output()
        .unwrap();
    assert!(result.status.success());
    String::from_utf8(result.stdout)
        .unwrap()
        .split_once("Commands:\n")
        .unwrap()
        .1
        .lines()
        .take_while(|line| !line.is_empty())
        .filter_map(|line| line.split_whitespace().next())
        .filter(|name| *name != "help")
        .map(str::to_owned)
        .collect()
}

#[test]
fn product_commands_are_local_media_operations() {
    let mut expected = vec![
        "workflow", "offload", "ascmhl", "proxy", "report", "project",
    ];
    if cfg!(feature = "gui") {
        expected.push("app");
    }
    assert_eq!(commands(&[]), expected);
    assert_eq!(
        commands(&["workflow"]),
        [
            "doctor",
            "next-roll",
            "undo-ingest",
            "plan",
            "card-intake",
            "make-proxies",
            "day-sync-prep",
            "release-check",
            "release-verify",
            "transcribe-sound"
        ]
    );
}

#[test]
fn copy_is_presented_as_the_native_workflow() {
    use onset_offload::strings::{EN, ES};
    assert_eq!(ES["switch.copy_plan_b"], "Copia verificada");
    assert_eq!(EN["switch.copy_plan_b"], "Verified copy");
}
