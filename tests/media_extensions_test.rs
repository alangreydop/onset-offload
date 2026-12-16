//! camera-media extensions are a single source of truth and cover
//! the raw vendor formats (RED/BRAW/ARRI/Canon), so proxies and reports are not
//! silently empty off the Sony/QuickTime path. RED before unifying the lists:
//! proxy/report only knew `[".mxf", ".mov", ".mp4", ".m4v"]`.

use std::fs;

use onset_offload::probe::media_files;
use onset_offload::{common, proxy, report, sync};

const RAW_CLIPS: [&str; 5] = [
    "A001_C001.R3D",
    "B002_0001.braw",
    "A003C004.ari",
    "C500_0005.crm",
    "EOS_0006.cr3",
];

#[test]
fn proxy_collects_raw_camera_formats_not_just_quicktime() {
    let tmp = tempfile::tempdir().unwrap();
    for name in RAW_CLIPS {
        fs::write(tmp.path().join(name), b"x").unwrap();
    }
    let hits = media_files(tmp.path(), &proxy::MEDIA_EXTENSIONS);
    assert_eq!(
        hits.len(),
        RAW_CLIPS.len(),
        "proxy must collect R3D/BRAW/ARI/CRM/CR3, got {hits:?}"
    );
}

#[test]
fn report_collects_raw_camera_formats_not_just_quicktime() {
    let tmp = tempfile::tempdir().unwrap();
    for name in RAW_CLIPS {
        fs::write(tmp.path().join(name), b"x").unwrap();
    }
    let hits = media_files(tmp.path(), &report::MEDIA_EXTENSIONS);
    assert_eq!(
        hits.len(),
        RAW_CLIPS.len(),
        "report must collect R3D/BRAW/ARI/CRM/CR3, got {hits:?}"
    );
}

#[test]
fn camera_collectors_share_one_extension_list() {
    // The drift between these three lists was the bug; pin them to one source.
    assert_eq!(proxy::MEDIA_EXTENSIONS, common::CAMERA_MEDIA_EXTENSIONS);
    assert_eq!(report::MEDIA_EXTENSIONS, common::CAMERA_MEDIA_EXTENSIONS);
    assert_eq!(
        sync::CAMERA_MEDIA_EXTENSIONS,
        common::CAMERA_MEDIA_EXTENSIONS
    );
}
