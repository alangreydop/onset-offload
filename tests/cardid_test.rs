//! Identify the camera card BEFORE ingest.
//! Signatures cross-checked against manufacturer docs, PRONOM, Adobe's XMP
//! toolkit and four open-source offload tools.

use std::fs;
use std::path::{Path, PathBuf};

use onset_offload::cardid::identify_card;

fn mkdirs(path: &Path) {
    fs::create_dir_all(path).unwrap();
}

fn card(dirs: &[&str], files: &[&str]) -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("CARD");
    mkdirs(&root);
    for d in dirs {
        mkdirs(&root.join(d));
    }
    for f in files {
        fs::write(root.join(f), b"x").unwrap();
    }
    (tmp, root)
}

fn assert_id(dirs: &[&str], files: &[&str], vendor: Option<&str>, format: &str, marker: &str) {
    let (_tmp, root) = card(dirs, files);
    let id = identify_card(&root)
        .unwrap_or_else(|| panic!("no identification for dirs={dirs:?} files={files:?}"));
    assert_eq!(
        id.vendor, vendor,
        "vendor for dirs={dirs:?} files={files:?}"
    );
    assert_eq!(
        id.format, format,
        "format for dirs={dirs:?} files={files:?}"
    );
    assert_eq!(
        id.marker, marker,
        "marker for dirs={dirs:?} files={files:?}"
    );
}

#[test]
fn identifies_sony_cinema_and_alpha_lines() {
    // FX6/FX9/Venice (XQD/CFexpress B): XDROOT/Clip with MXF + M01.XML.
    assert_id(&["XDROOT/Clip"], &[], Some("Sony"), "XAVC/XDCAM", "XDROOT");
    // XDCAM disc/card signature file, no XDROOT dir.
    assert_id(
        &[],
        &["DISCMETA.XML"],
        Some("Sony"),
        "XDCAM",
        "DISCMETA.XML",
    );
    // Alpha/FX3/FX30 (SD/CFexpress A): PRIVATE/M4ROOT/CLIP with MP4 + XML.
    assert_id(
        &["PRIVATE/M4ROOT/CLIP", "DCIM/100MSDCF"],
        &[],
        Some("Sony"),
        "XAVC S",
        "PRIVATE/M4ROOT",
    );
    // XDCAM EX legacy (SxS).
    assert_id(&["BPAV"], &[], Some("Sony"), "XDCAM EX", "BPAV");
    // Sony stills-only card.
    assert_id(
        &["DCIM/100MSDCF"],
        &[],
        Some("Sony"),
        "DCIM",
        "DCIM/100MSDCF",
    );
}

#[test]
fn identifies_panasonic_p2_and_avchd() {
    // P2: CONTENTS with separate VIDEO/AUDIO essence (LASTCLIP.TXT in root).
    assert_id(
        &["CONTENTS/VIDEO", "CONTENTS/AUDIO", "CONTENTS/CLIP"],
        &["LASTCLIP.TXT"],
        Some("Panasonic"),
        "P2",
        "LASTCLIP.TXT",
    );
    // P2 without LASTCLIP.TXT still identified by the CONTENTS split.
    assert_id(
        &["CONTENTS/VIDEO", "CONTENTS/AUDIO"],
        &[],
        Some("Panasonic"),
        "P2",
        "CONTENTS/VIDEO+AUDIO",
    );
    // AVCHD (Sony/Panasonic/Canon consumer): PRIVATE/AVCHD/BDMV/STREAM .MTS.
    assert_id(
        &["PRIVATE/AVCHD/BDMV/STREAM"],
        &[],
        None,
        "AVCHD",
        "PRIVATE/AVCHD",
    );
    // AVCHD variant with BDMV at the top level.
    assert_id(&["BDMV/STREAM"], &[], None, "AVCHD", "BDMV");
}

#[test]
fn identifies_canon_xf_and_stills() {
    // Cinema EOS XF: CONTENTS/CLIPS001/AA0001 with MXF + CIF + INDEX.MIF.
    assert_id(
        &["CONTENTS/CLIPS001/AA0001"],
        &[],
        Some("Canon"),
        "XF",
        "CONTENTS/CLIPS001",
    );
    assert_id(
        &["DCIM/100CANON"],
        &[],
        Some("Canon"),
        "DCIM",
        "DCIM/100CANON",
    );
}

#[test]
fn identifies_red_mags() {
    // Full mag: <reel>.RDM containing <clip>.RDC with spanning R3D.
    assert_id(
        &["A001_0501AB.RDM/A001_C001_0501XX.RDC"],
        &[],
        Some("RED"),
        "REDCODE",
        "A001_0501AB.RDM",
    );
    // A bare .RDC (clip folder) also identifies.
    assert_id(
        &["A001_C001_0501XX.RDC"],
        &[],
        Some("RED"),
        "REDCODE",
        "A001_C001_0501XX.RDC",
    );
}

#[test]
fn identifies_arri_reels_by_clip_naming() {
    // ALEXA Mini/35 (ARRI UDF): MXF clips FLAT in the root, one per take,
    // named <Cam><Reel3>C<Clip3>_<YYMMDD>_<CamID4>. No marker folder exists —
    // the naming pattern IS the signature.
    assert_id(
        &[],
        &["A003C031_190321_R42L.mxf", "A003C032_190321_R42L.mxf"],
        Some("ARRI"),
        "MXF",
        "A003C031_190321_R42L.mxf",
    );
    // Classic ARRIRAW: .ari frame sequences.
    assert_id(
        &[],
        &["A001C001_260101_R1AB.ari"],
        Some("ARRI"),
        "ARRIRAW",
        "A001C001_260101_R1AB.ari",
    );
}

#[test]
fn identifies_blackmagic_flat_braw() {
    assert_id(
        &[],
        &["A001_08151034_C002.braw"],
        Some("Blackmagic"),
        "BRAW",
        "A001_08151034_C002.braw",
    );
}

#[test]
fn identifies_drones_and_action_cams() {
    // DJI old naming (100MEDIA) and new (DJI_001), with .SRT telemetry.
    assert_id(
        &["DCIM/100MEDIA"],
        &[],
        Some("DJI"),
        "DCIM",
        "DCIM/100MEDIA",
    );
    assert_id(&["DCIM/DJI_001"], &[], Some("DJI"), "DCIM", "DCIM/DJI_001");
    assert_id(
        &["DCIM/100GOPRO"],
        &[],
        Some("GoPro"),
        "DCIM",
        "DCIM/100GOPRO",
    );
}

#[test]
fn identifies_generic_dcf_and_audio_recorders() {
    // Any DCF-compliant stills camera: DCIM with NNNxxxxx subdirs.
    assert_id(&["DCIM/100ABCDE"], &[], None, "DCIM", "DCIM/100ABCDE");
    // Audio recorder (Sound Devices/Zoom): loose broadcast WAVs, no video.
    assert_id(
        &[],
        &["MixPre-001.WAV", "MixPre-002.WAV"],
        None,
        "WAV",
        "MixPre-001.WAV",
    );
}

#[test]
fn never_identifies_project_roots_backups_or_plain_folders() {
    // Our own destination tree.
    let (_tmp, root) = card(&["01_PRODUCTION/20260706_EP101_Day01_MU"], &[]);
    assert!(
        identify_card(&root).is_none(),
        "project root must not identify"
    );

    // A Time Machine / CCC backup disk NEVER identifies, even with DCIM
    // inside (cardflow anti-signature): scanning a backup as a card is wrong.
    let (_tmp2, backup) = card(&["Backups.backupdb", "DCIM/100MSDCF"], &[]);
    assert!(
        identify_card(&backup).is_none(),
        "backup disk must not identify"
    );

    // A folder of generic editorial files is not a card.
    let (_tmp3, work) = card(&[], &["notes.txt", "cut_v1.mov"]);
    assert!(
        identify_card(&work).is_none(),
        "work disk must not identify"
    );

    // Loose WAVs mixed with video files → not an audio recorder card.
    let (_tmp4, mixed) = card(&[], &["mix.wav", "cut_v1.mov"]);
    assert!(
        identify_card(&mixed).is_none(),
        "mixed media folder must not identify as recorder"
    );
}

#[test]
fn detects_a_source_that_is_the_interior_of_a_card() {
    use onset_offload::cardid::card_ancestor;

    // The operator picked /CARD/PRIVATE/M4ROOT/CLIP as source (where the
    // clips "are" in Finder): the MP4s would copy verified — and the M01.XML
    // sidecars, proxies and thumbnails would be left behind on a card that
    // then gets formatted. The card root is 3 levels up.
    let tmp = tempfile::tempdir().unwrap();
    let card = tmp.path().join("SONY_CARD");
    mkdirs(&card.join("PRIVATE/M4ROOT/CLIP"));
    mkdirs(&card.join("PRIVATE/M4ROOT/SUB"));
    let (root, id) = card_ancestor(&card.join("PRIVATE/M4ROOT/CLIP"), 4)
        .expect("CLIP inside M4ROOT must resolve to its card root");
    assert_eq!(root, card);
    assert_eq!(id.label(), "Sony · XAVC S");

    // P2's worst case: CONTENTS/VIDEO as source copies picture and LOSES
    // the audio (separate MXF essence under CONTENTS/AUDIO).
    let p2 = tmp.path().join("P2_CARD");
    mkdirs(&p2.join("CONTENTS/VIDEO"));
    mkdirs(&p2.join("CONTENTS/AUDIO"));
    let (root, id) = card_ancestor(&p2.join("CONTENTS/VIDEO"), 4)
        .expect("CONTENTS/VIDEO must resolve to its P2 card root");
    assert_eq!(root, p2);
    assert_eq!(id.vendor, Some("Panasonic"));

    // The card ROOT itself is not an interior — correctly assigned source.
    assert!(
        card_ancestor(&card, 4).is_none(),
        "the card root itself must not flag"
    );

    // A folder with no card above it never flags.
    let plain = tmp.path().join("work/folder");
    mkdirs(&plain);
    assert!(
        card_ancestor(&plain, 4).is_none(),
        "a plain folder must not flag"
    );
}
