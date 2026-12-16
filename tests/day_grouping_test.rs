// Cross-midnight day grouping.
// A shoot day offloaded across midnight lives in two dated folders; day-level
// reads treat the group (episode, day, unit) as one jornada, date free to vary.
use std::fs;
use std::path::Path;

use onset_offload::common::{canonical_shootday, day_group_slugs, day_key, parse_shootday_slug};
use onset_offload::project::LayoutSpec;
use onset_offload::sync;

const PRE: &str = "20260612_EP101_Day02_MU"; // session 1, before midnight
const POST: &str = "20260613_EP101_Day02_MU"; // session 2, after midnight

fn mkdirs(path: &Path) {
    fs::create_dir_all(path).unwrap();
}

fn s(text: &str) -> String {
    text.to_string()
}

// --- slug parsing / day key --------------------------------------------------

#[test]
fn parse_shootday_slug_splits_fields() {
    assert_eq!(
        parse_shootday_slug(PRE),
        Some((s("20260612"), s("EP101"), s("Day02"), s("MU")))
    );
}

#[test]
fn parse_shootday_slug_episode_may_contain_underscore() {
    assert_eq!(
        parse_shootday_slug("20260612_Block_01_Day02_MU"),
        Some((s("20260612"), s("Block_01"), s("Day02"), s("MU")))
    );
}

#[test]
fn parse_shootday_slug_rejects_non_slugs() {
    assert_eq!(parse_shootday_slug("SYNC"), None);
    assert_eq!(parse_shootday_slug(".DS_Store"), None);
    assert_eq!(parse_shootday_slug("notadate_EP101_Day02_MU"), None);
}

#[test]
fn day_key_ignores_only_the_date() {
    assert_eq!(day_key(PRE), Some((s("EP101"), s("Day02"), s("MU"))));
    assert_eq!(day_key(POST), day_key(PRE));
    assert_ne!(day_key("20260611_EP101_Day01_MU"), day_key(PRE));
    assert_ne!(day_key("20260612_EP101_Day02_SU"), day_key(PRE));
    assert_eq!(day_key("SYNC"), None);
}

// --- day_group_slugs / canonical_shootday ------------------------------------

fn make_prod(root: &Path, slugs: &[&str]) {
    for slug in slugs {
        mkdirs(&root.join("01_PRODUCTION").join(slug));
    }
}

#[test]
fn day_group_slugs_unions_dates_and_sorts_chronologically() {
    let tmp = tempfile::tempdir().unwrap();
    make_prod(
        tmp.path(),
        &[
            POST,
            PRE,
            "20260611_EP101_Day01_MU",
            "20260612_EP101_Day02_SU",
        ],
    );
    assert_eq!(
        day_group_slugs(tmp.path(), POST, "01_PRODUCTION"),
        vec![s(PRE), s(POST)]
    );
}

#[test]
fn day_group_slugs_falls_back_to_requested_when_dir_absent() {
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(
        day_group_slugs(tmp.path(), PRE, "01_PRODUCTION"),
        vec![s(PRE)]
    );
}

#[test]
fn canonical_shootday_is_earliest_existing_folder() {
    let tmp = tempfile::tempdir().unwrap();
    make_prod(tmp.path(), &[POST, PRE]);
    assert_eq!(
        canonical_shootday(tmp.path(), POST, "01_PRODUCTION"),
        s(PRE)
    );
}

#[test]
fn canonical_shootday_ignores_a_nonexistent_earlier_request() {
    // The requested day has no folder, but it touches the group (0611 → 0612):
    // the canonical is still the earliest folder that exists.
    let tmp = tempfile::tempdir().unwrap();
    make_prod(tmp.path(), &[PRE, POST]);
    assert_eq!(
        canonical_shootday(tmp.path(), "20260611_EP101_Day02_MU", "01_PRODUCTION"),
        s(PRE)
    );
}

// --- the same day label reused on unrelated dates (Albacete, 2026-09-21) ----
// Six shoots on EXT SSD1 were all named `*_EP101_Day01_MU` (June to September).
// Grouping on (episode, day, unit) alone merged them all under the earliest
// date. Only a chain of consecutive calendar days is one jornada.

#[test]
fn day_group_slugs_does_not_merge_a_reused_label_on_distant_dates() {
    let tmp = tempfile::tempdir().unwrap();
    make_prod(
        tmp.path(),
        &[
            "20260611_EP101_Day01_MU",
            "20260724_EP101_Day01_MU",
            "20260812_EP101_Day01_MU",
            "20260815_EP101_Day01_MU",
            "20260917_EP101_Day01_MU",
        ],
    );
    assert_eq!(
        day_group_slugs(tmp.path(), "20260917_EP101_Day01_MU", "01_PRODUCTION"),
        vec![s("20260917_EP101_Day01_MU")]
    );
    assert_eq!(
        canonical_shootday(tmp.path(), "20260917_EP101_Day01_MU", "01_PRODUCTION"),
        s("20260917_EP101_Day01_MU")
    );
}

#[test]
fn day_group_slugs_chains_consecutive_days_only() {
    let tmp = tempfile::tempdir().unwrap();
    make_prod(
        tmp.path(),
        &[
            "20260612_EP101_Day03_MU",
            "20260613_EP101_Day03_MU",
            "20260614_EP101_Day03_MU",
            "20260616_EP101_Day03_MU", // gap on the 15th: another shoot
        ],
    );
    let chain = vec![
        s("20260612_EP101_Day03_MU"),
        s("20260613_EP101_Day03_MU"),
        s("20260614_EP101_Day03_MU"),
    ];
    assert_eq!(
        day_group_slugs(tmp.path(), "20260614_EP101_Day03_MU", "01_PRODUCTION"),
        chain
    );
    assert_eq!(
        day_group_slugs(tmp.path(), "20260612_EP101_Day03_MU", "01_PRODUCTION"),
        chain
    );
    assert_eq!(
        day_group_slugs(tmp.path(), "20260616_EP101_Day03_MU", "01_PRODUCTION"),
        vec![s("20260616_EP101_Day03_MU")]
    );
}

#[test]
fn day_group_chain_crosses_month_boundaries() {
    let tmp = tempfile::tempdir().unwrap();
    make_prod(
        tmp.path(),
        &["20260630_EP101_Day05_MU", "20260701_EP101_Day05_MU"],
    );
    assert_eq!(
        day_group_slugs(tmp.path(), "20260701_EP101_Day05_MU", "01_PRODUCTION"),
        vec![s("20260630_EP101_Day05_MU"), s("20260701_EP101_Day05_MU")]
    );
}

#[test]
fn canonical_shootday_of_a_distant_nonexistent_request_is_the_request() {
    let tmp = tempfile::tempdir().unwrap();
    make_prod(tmp.path(), &[PRE, POST]);
    assert_eq!(
        canonical_shootday(tmp.path(), "20260601_EP101_Day02_MU", "01_PRODUCTION"),
        s("20260601_EP101_Day02_MU")
    );
}

// --- collect_sync_sources / day-sync-prep ------------------------------------

fn seed_split_media(root: &Path) {
    // C1 lands pre-midnight; C2 + sound land post-midnight.
    let cam_pre = root
        .join("01_PRODUCTION")
        .join(PRE)
        .join("Camera_Media")
        .join("A_CAM_A001");
    mkdirs(&cam_pre);
    fs::write(cam_pre.join("A_CAM_0001.MXF"), b"x").unwrap();
    let cam_post = root
        .join("01_PRODUCTION")
        .join(POST)
        .join("Camera_Media")
        .join("B_CAM_A001");
    mkdirs(&cam_post);
    fs::write(cam_post.join("B_CAM_0001.MXF"), b"x").unwrap();
    let snd_post = root
        .join("01_PRODUCTION")
        .join(POST)
        .join("Sound_Media")
        .join("S001");
    mkdirs(&snd_post);
    fs::write(snd_post.join("T01.wav"), b"x").unwrap();
}

#[test]
fn collect_sync_sources_unions_across_dated_folders() {
    let tmp = tempfile::tempdir().unwrap();
    seed_split_media(tmp.path());

    let (rows, warnings) = sync::collect_sync_sources(&LayoutSpec::default(), tmp.path(), POST);

    let mut names: Vec<String> = rows.iter().map(|r| r.filename.clone()).collect();
    names.sort();
    assert_eq!(
        names,
        vec![s("A_CAM_0001.MXF"), s("B_CAM_0001.MXF"), s("T01.wav")]
    );
    assert!(!warnings.iter().any(|w| w == "No camera media found"));
    assert!(!warnings.iter().any(|w| w == "No sound media found"));
}

/// los segmentos de spanning de un mismo clip (carpeta .RDC) son
/// UNA fila de sync, no N clips falsos en el timeline. El segmento primario
/// (_001) representa al clip.
#[test]
fn sync_rows_collapse_spanning_segments_into_one_row_per_clip() {
    let tmp = tempfile::tempdir().unwrap();
    let rdc = tmp
        .path()
        .join("01_PRODUCTION")
        .join(POST)
        .join("Camera_Media")
        .join("R1_RED_A001")
        .join("A001_C001_0101A7.RDC");
    mkdirs(&rdc);
    fs::write(rdc.join("A001_C001_0101A7_001.R3D"), b"x").unwrap();
    fs::write(rdc.join("A001_C001_0101A7_002.R3D"), b"x").unwrap();

    let (rows, _) = sync::collect_sync_sources(&LayoutSpec::default(), tmp.path(), POST);
    let camera: Vec<_> = rows.iter().filter(|r| r.media_kind == "camera").collect();
    assert_eq!(camera.len(), 1, "un clip con spanning = una fila, no dos");
    assert!(
        camera[0].filename.ends_with("_001.R3D"),
        "{}",
        camera[0].filename
    );
    assert_eq!(camera[0].roll, "R1_RED_A001");
}

#[test]
fn day_sync_prep_writes_one_package_under_canonical_date() {
    let tmp = tempfile::tempdir().unwrap();
    seed_split_media(tmp.path());

    // Operator runs after midnight (passes POST); package must land under PRE.
    let dir = sync::write_sync_package(&LayoutSpec::default(), tmp.path(), POST, "25").unwrap();
    assert!(dir.ends_with(format!("02_DAILIES/{PRE}/SYNC")));

    let sync_dir = tmp.path().join("02_DAILIES").join(PRE).join("SYNC");
    assert!(sync_dir.join(format!("{PRE}_sync_sources.csv")).exists());
    assert!(sync_dir.join(format!("{PRE}_sync_input.xml")).exists());
    // No duplicate package under the post-midnight date.
    assert!(!tmp
        .path()
        .join("02_DAILIES")
        .join(POST)
        .join("SYNC")
        .exists());

    let csv = fs::read_to_string(sync_dir.join(format!("{PRE}_sync_sources.csv"))).unwrap();
    for clip in ["A_CAM_0001.MXF", "B_CAM_0001.MXF", "T01.wav"] {
        assert!(csv.contains(clip), "csv missing {clip}");
    }
}
