// FCP7 grammar — Rust port of the original suite. Validates the
// Resolve-replica structure (envelope, per-camera video tracks without a
// <name>, full clipitem grammar, linked camera audio, per-channel WAV
// expansion, TC layout, dedupe) by parsing the emitted document.
use std::fs;

use onset_offload::sync::{self, SyncRow};
use roxmltree::{Document, Node};

const FPS: i64 = 25;

fn camera_row_full(
    filename: &str,
    camera: &str,
    timecode: &str,
    duration: &str,
    channels: &str,
) -> SyncRow {
    SyncRow {
        media_kind: "camera".into(),
        track: camera.into(),
        roll: format!("{camera}_A001"),
        source: format!("{camera}_A001"),
        path: format!("/Volumes/TEST/01_PRODUCTION/day/Camera_Media/{camera}_A001/{filename}"),
        filename: filename.into(),
        duration: duration.into(),
        fps: "25/1".into(),
        timecode: timecode.into(),
        time_reference: String::new(),
        audio_channels: channels.into(),
        sample_rate: "48000".into(),
        codec: "h264".into(),
        width: "3840".into(),
        height: "2160".into(),
        size: "10".into(),
        mtime: "100".into(),
    }
}

fn camera_row(filename: &str, camera: &str, timecode: &str) -> SyncRow {
    camera_row_full(filename, camera, timecode, "10.0", "8")
}

fn sound_row(filename: &str, time_reference: &str, duration: &str, channels: &str) -> SyncRow {
    SyncRow {
        media_kind: "sound".into(),
        track: "SOUND".into(),
        roll: "S001".into(),
        source: "S001".into(),
        path: format!("/Volumes/TEST/01_PRODUCTION/day/Sound_Media/S001/{filename}"),
        filename: filename.into(),
        duration: duration.into(),
        fps: String::new(),
        timecode: String::new(),
        time_reference: time_reference.into(),
        audio_channels: channels.into(),
        sample_rate: "48000".into(),
        codec: "pcm_s24le".into(),
        width: String::new(),
        height: String::new(),
        size: "10".into(),
        mtime: "100".into(),
    }
}

fn render(rows: &[SyncRow]) -> String {
    render_rate(rows, sync::Rate::non_drop(FPS))
}

fn render_rate(rows: &[SyncRow], rate: sync::Rate) -> String {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("out.xml");
    sync::write_fcp7_xml(&path, "20260611_EP101_Day01_MU", rows, rate).unwrap();
    fs::read_to_string(&path).unwrap()
}

#[test]
fn ntsc_2997_sequence_emits_drop_frame_grammar() {
    let rows = vec![camera_row("A.MXF", "A_CAM", "01:00:00;00")];
    // 29.97 drop-frame: timebase 30 + ntsc TRUE + displayformat DF (Apple FCP7 XML).
    let xml = render_rate(
        &rows,
        sync::Rate {
            timebase: 30,
            ntsc: true,
            drop: true,
        },
    );
    assert!(
        xml.contains("<ntsc>TRUE</ntsc>"),
        "missing ntsc TRUE: {xml}"
    );
    assert!(
        xml.contains("<timebase>30</timebase>"),
        "missing timebase 30: {xml}"
    );
    assert!(
        xml.contains("<displayformat>DF</displayformat>"),
        "missing DF: {xml}"
    );
    assert!(
        !xml.contains("<displayformat>NDF</displayformat>"),
        "DF seq leaked NDF: {xml}"
    );

    // The PAL/25 default stays non-drop, non-NTSC (byte-identity guard sibling).
    let pal = render(&rows);
    assert!(pal.contains("<ntsc>FALSE</ntsc>"), "PAL lost ntsc FALSE");
    assert!(
        pal.contains("<displayformat>NDF</displayformat>"),
        "PAL lost NDF"
    );
    assert!(
        !pal.contains("<displayformat>DF</displayformat>"),
        "PAL leaked DF"
    );
}

/// FCP7 documents carry `<!DOCTYPE xmeml>`; roxmltree rejects DTDs by default.
fn parse(xml: &str) -> Document<'_> {
    Document::parse_with_options(
        xml,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        },
    )
    .unwrap()
}

fn child<'a, 'i>(n: Node<'a, 'i>, tag: &str) -> Node<'a, 'i> {
    n.children()
        .find(|c| c.has_tag_name(tag))
        .unwrap_or_else(|| panic!("missing child <{tag}>"))
}

fn child_opt<'a, 'i>(n: Node<'a, 'i>, tag: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| c.has_tag_name(tag))
}

fn ctext(n: Node, tag: &str) -> String {
    child(n, tag).text().unwrap_or("").to_string()
}

fn tagnames(n: Node) -> Vec<String> {
    n.children()
        .filter(|c| c.is_element())
        .map(|c| c.tag_name().name().to_string())
        .collect()
}

fn clipitems<'a, 'i>(track: Node<'a, 'i>) -> Vec<Node<'a, 'i>> {
    track
        .children()
        .filter(|c| c.has_tag_name("clipitem"))
        .collect()
}

fn tracks<'a, 'i>(section: Node<'a, 'i>) -> Vec<Node<'a, 'i>> {
    section
        .children()
        .filter(|c| c.has_tag_name("track"))
        .collect()
}

/// (sequence, video section, audio section) navigated by path, not by
/// descendants (each <file> also has nested <video>/<audio>).
fn nav<'a, 'i>(doc: &'a Document<'i>) -> (Node<'a, 'i>, Node<'a, 'i>, Node<'a, 'i>) {
    let xmeml = doc.root_element();
    let seq = child(xmeml, "sequence");
    let media = child(seq, "media");
    (seq, child(media, "video"), child(media, "audio"))
}

fn link_pairs(clip: Node) -> Vec<(String, Option<String>)> {
    clip.children()
        .filter(|c| c.has_tag_name("link"))
        .map(|l| {
            (
                ctext(l, "linkclipref"),
                child_opt(l, "mediatype").and_then(|m| m.text().map(str::to_string)),
            )
        })
        .collect()
}

#[test]
fn timecode_helpers_roundtrip() {
    assert_eq!(sync::timecode_to_frames("10:12:32:00", FPS), 918800);
    assert_eq!(sync::frames_to_timecode(918800, FPS), "10:12:32:00");
    assert_eq!(
        sync::timecode_to_frames("09:52:20;06", FPS),
        (9 * 3600 + 52 * 60 + 20) * FPS + 6
    );
    assert_eq!(sync::timecode_to_frames("", FPS), 0);
}

#[test]
fn row_timecode_uses_bwf_time_reference_for_wav() {
    let row = sound_row("CONSUELOT01.wav", "1764096001", "46.0", "4");
    assert_eq!(sync::row_timecode_frames(&row, FPS), 918800);
    assert_eq!(
        sync::row_timecode_frames(&camera_row("A.MXF", "A_CAM", "10:12:40:09"), FPS),
        919009
    );
}

#[test]
fn fcp7_document_envelope_and_sequence_header() {
    let xml = render(&[camera_row("A_CAM_0001.MXF", "A_CAM", "10:00:00:00")]);
    assert!(xml.lines().nth(1).unwrap().contains("<!DOCTYPE xmeml>"));
    let doc = parse(&xml);
    let xmeml = doc.root_element();
    assert_eq!(xmeml.tag_name().name(), "xmeml");
    assert_eq!(xmeml.attribute("version"), Some("5"));
    let (seq, _, _) = nav(&doc);
    assert_eq!(ctext(child(seq, "rate"), "timebase"), "25");
    assert_eq!(ctext(child(seq, "rate"), "ntsc"), "FALSE");
    assert_eq!(ctext(seq, "in"), "-1");
    assert_eq!(ctext(seq, "out"), "-1");
    let tc = child(seq, "timecode");
    assert_eq!(ctext(tc, "string"), "01:00:00:00");
    assert_eq!(ctext(tc, "frame"), (3600 * FPS).to_string());
    assert_eq!(ctext(tc, "displayformat"), "NDF");
    assert_eq!(ctext(child(tc, "rate"), "timebase"), "25");
}

#[test]
fn fcp7_video_tracks_group_by_camera_without_name_element() {
    let rows = [
        camera_row("A_CAM_0001.MXF", "A_CAM", "10:00:00:00"),
        camera_row("B_CAM_0001.MXF", "B_CAM", "10:00:05:00"),
        camera_row("A_CAM_0002.MXF", "A_CAM", "10:01:00:00"),
    ];
    let xml = render(&rows);
    let doc = parse(&xml);
    let (_, video, _) = nav(&doc);
    let vtracks = tracks(video);
    assert_eq!(vtracks.len(), 2);
    for t in &vtracks {
        assert!(child_opt(*t, "name").is_none());
        let tags = tagnames(*t);
        assert_eq!(
            &tags[tags.len() - 2..],
            &["enabled".to_string(), "locked".to_string()]
        );
        assert_eq!(ctext(*t, "enabled"), "TRUE");
        assert_eq!(ctext(*t, "locked"), "FALSE");
    }
    let names: Vec<Vec<String>> = vtracks
        .iter()
        .map(|t| clipitems(*t).iter().map(|c| ctext(*c, "name")).collect())
        .collect();
    assert_eq!(
        names,
        vec![
            vec!["A_CAM_0001.MXF".to_string(), "A_CAM_0002.MXF".to_string()],
            vec!["B_CAM_0001.MXF".to_string()],
        ]
    );
    let sc = child(child(video, "format"), "samplecharacteristics");
    assert_eq!(ctext(sc, "width"), "3840");
    assert_eq!(ctext(sc, "height"), "2160");
    assert_eq!(ctext(sc, "pixelaspectratio"), "square");
}

#[test]
fn fcp7_video_clipitem_grammar() {
    let xml = render(&[camera_row("A_CAM_0001.MXF", "A_CAM", "09:52:20:06")]);
    let doc = parse(&xml);
    let (_, video, _) = nav(&doc);
    let clip = clipitems(child(video, "track"))[0];
    assert_eq!(clip.attribute("id"), Some("A_CAM_0001.MXF 0"));
    assert_eq!(
        tagnames(clip),
        [
            "name",
            "duration",
            "rate",
            "start",
            "end",
            "enabled",
            "in",
            "out",
            "file",
            "compositemode",
            "filter",
            "filter",
            "filter",
            "link",
            "link",
            "comments",
        ]
    );
    assert_eq!(ctext(child(clip, "rate"), "timebase"), "25");
    assert_eq!(ctext(clip, "compositemode"), "normal");
    let effects: Vec<String> = clip
        .children()
        .filter(|c| c.has_tag_name("filter"))
        .map(|f| ctext(child(f, "effect"), "name"))
        .collect();
    assert_eq!(effects, ["Basic Motion", "Crop", "Opacity"]);
    let first_filter = clip.children().find(|c| c.has_tag_name("filter")).unwrap();
    assert_eq!(ctext(child(first_filter, "effect"), "effectid"), "basic");
    assert_eq!(
        link_pairs(clip),
        [
            ("A_CAM_0001.MXF 0".to_string(), None),
            ("A_CAM_0001.MXF 3".to_string(), None)
        ]
    );
    let file = child(clip, "file");
    assert_eq!(file.attribute("id"), Some("A_CAM_0001.MXF 2"));
    assert_eq!(
        tagnames(file),
        ["duration", "rate", "name", "pathurl", "timecode", "media"]
    );
    assert!(ctext(file, "pathurl").starts_with("file:///"));
    assert_eq!(ctext(child(file, "timecode"), "string"), "09:52:20:06");
    assert_eq!(ctext(child(file, "timecode"), "displayformat"), "NDF");
    let sc = child(
        child(child(file, "media"), "video"),
        "samplecharacteristics",
    );
    assert_eq!(ctext(sc, "width"), "3840");
    assert_eq!(
        ctext(child(child(file, "media"), "audio"), "channelcount"),
        "8"
    );
}

#[test]
fn fcp7_camera_audio_clipitem_linked_to_video() {
    let xml = render(&[camera_row("A_CAM_0001.MXF", "A_CAM", "09:52:20:06")]);
    let doc = parse(&xml);
    let (_, _, audio) = nav(&doc);
    let atracks = tracks(audio);
    assert_eq!(atracks.len(), 1);
    let clip = clipitems(atracks[0])[0];
    assert_eq!(clip.attribute("id"), Some("A_CAM_0001.MXF 3"));
    let file = child(clip, "file");
    assert_eq!(file.attribute("id"), Some("A_CAM_0001.MXF 2"));
    assert_eq!(file.children().filter(|c| c.is_element()).count(), 0);
    assert_eq!(ctext(child(clip, "sourcetrack"), "mediatype"), "audio");
    assert_eq!(ctext(child(clip, "sourcetrack"), "trackindex"), "1");
    let effects: Vec<String> = clip
        .children()
        .filter(|c| c.has_tag_name("filter"))
        .map(|f| ctext(child(f, "effect"), "name"))
        .collect();
    assert_eq!(effects, ["Audio Levels", "Audio Pan"]);
    assert_eq!(
        link_pairs(clip),
        [
            ("A_CAM_0001.MXF 0".to_string(), Some("video".to_string())),
            ("A_CAM_0001.MXF 3".to_string(), None)
        ]
    );
}

#[test]
fn fcp7_camera_without_audio_has_no_audio_clipitem() {
    let xml = render(&[camera_row_full(
        "DRONE_0001.MP4",
        "DRONE",
        "00:00:00:00",
        "10.0",
        "",
    )]);
    let doc = parse(&xml);
    let (_, video, audio) = nav(&doc);
    assert_eq!(tracks(audio).len(), 0);
    let clip = clipitems(child(video, "track"))[0];
    assert_eq!(
        clip.children().filter(|c| c.has_tag_name("link")).count(),
        0
    );
    assert!(child_opt(child(child(clip, "file"), "media"), "audio").is_none());
}

#[test]
fn fcp7_sound_wav_expands_one_clipitem_per_channel() {
    let rows = [
        sound_row("CONSUELOT01.wav", "1764096001", "46.0", "4"),
        sound_row("CONSUELOT02.wav", "1768032001", "46.0", "3"),
    ];
    let xml = render(&rows);
    let doc = parse(&xml);
    let (_, _, audio) = nav(&doc);
    let atracks = tracks(audio);
    assert_eq!(atracks.len(), 4);
    assert_eq!(
        atracks
            .iter()
            .map(|t| clipitems(*t).len())
            .collect::<Vec<_>>(),
        [2, 2, 2, 1]
    );
    let first = clipitems(atracks[0])[0];
    assert_eq!(first.attribute("id"), Some("CONSUELOT01.wav 0"));
    let file = child(first, "file");
    assert_eq!(file.attribute("id"), Some("CONSUELOT01.wav 1"));
    assert_eq!(ctext(child(file, "timecode"), "string"), "10:12:32:00");
    assert_eq!(ctext(child(file, "timecode"), "frame"), "918800");
    assert_eq!(
        ctext(child(child(file, "media"), "audio"), "channelcount"),
        "4"
    );
    assert_eq!(ctext(child(first, "sourcetrack"), "trackindex"), "1");

    let chan_ids: Vec<Option<&str>> = atracks
        .iter()
        .map(|t| clipitems(*t)[0].attribute("id"))
        .collect();
    assert_eq!(
        chan_ids,
        [
            Some("CONSUELOT01.wav 0"),
            Some("CONSUELOT01.wav 2"),
            Some("CONSUELOT01.wav 3"),
            Some("CONSUELOT01.wav 4")
        ]
    );
    let second = clipitems(atracks[1])[0];
    assert_eq!(
        child(second, "file")
            .children()
            .filter(|c| c.is_element())
            .count(),
        0
    );
    assert_eq!(ctext(child(second, "sourcetrack"), "trackindex"), "2");
    assert_eq!(
        link_pairs(second),
        [
            ("CONSUELOT01.wav 0".to_string(), Some("audio".to_string())),
            ("CONSUELOT01.wav 2".to_string(), None),
            ("CONSUELOT01.wav 3".to_string(), None),
            ("CONSUELOT01.wav 4".to_string(), None),
        ]
    );
}

#[test]
fn fcp7_wav_link_order_matches_resolve_writer() {
    let xml = render(&[sound_row("CONSUELOT01.wav", "1764096001", "46.0", "4")]);
    let doc = parse(&xml);
    let (_, _, audio) = nav(&doc);
    let ascending = [
        "CONSUELOT01.wav 0",
        "CONSUELOT01.wav 2",
        "CONSUELOT01.wav 3",
        "CONSUELOT01.wav 4",
    ];
    let channel_id = |c: usize| ascending[c - 1].to_string();
    for (i, track) in tracks(audio).iter().enumerate() {
        let channel = i + 1;
        let clip = clipitems(*track)[0];
        let refs: Vec<String> = link_pairs(clip).into_iter().map(|(r, _)| r).collect();
        assert_eq!(refs, ascending, "channel {channel}");
        let with_mediatype: std::collections::BTreeSet<String> = link_pairs(clip)
            .into_iter()
            .filter(|(_, m)| m.is_some())
            .map(|(r, _)| r)
            .collect();
        // mediatype only on links to clipitems emitted earlier (previous channels).
        let expected: std::collections::BTreeSet<String> = (1..channel).map(channel_id).collect();
        assert_eq!(with_mediatype, expected, "channel {channel}");
    }
}

#[test]
fn fcp7_layout_orders_by_timecode_and_concatenates() {
    let rows = [
        camera_row_full("A_CAM_0002.MXF", "A_CAM", "11:00:00:00", "4.0", "8"),
        camera_row_full("A_CAM_0001.MXF", "A_CAM", "10:00:00:00", "2.0", "8"),
        sound_row("CONSUELOT01.wav", "1764096001", "46.0", "4"),
    ];
    let xml = render(&rows);
    let doc = parse(&xml);
    let (seq, video, _) = nav(&doc);
    let clips = clipitems(child(video, "track"));
    assert_eq!(
        clips.iter().map(|c| ctext(*c, "name")).collect::<Vec<_>>(),
        ["A_CAM_0001.MXF", "A_CAM_0002.MXF"]
    );
    assert_eq!(
        clips
            .iter()
            .map(|c| (ctext(*c, "start"), ctext(*c, "end")))
            .collect::<Vec<_>>(),
        [
            ("0".to_string(), "50".to_string()),
            ("50".to_string(), "150".to_string())
        ]
    );
    assert_eq!(
        clips
            .iter()
            .map(|c| (ctext(*c, "in"), ctext(*c, "out")))
            .collect::<Vec<_>>(),
        [
            ("0".to_string(), "50".to_string()),
            ("0".to_string(), "100".to_string())
        ]
    );
    // Sequence duration = latest track end (sound is 46s), not the global sum.
    assert_eq!(ctext(seq, "duration"), (46 * FPS).to_string());
}

#[test]
fn fcp7_dedupes_identical_media_reingested_in_two_rolls() {
    let mut first = camera_row("B_CAM_0053.MXF", "B_CAM", "10:12:40:09");
    first.roll = "B_CAM_A001".into();
    first.path = "/Volumes/TEST/01_PRODUCTION/day/Camera_Media/B_CAM_A001/B_CAM_0053.MXF".into();
    let mut second = camera_row("B_CAM_0053.MXF", "B_CAM", "10:12:40:09");
    second.roll = "B_CAM_A002".into();
    second.path = "/Volumes/TEST/01_PRODUCTION/day/Camera_Media/B_CAM_A002/B_CAM_0053.MXF".into();

    let (deduped, warnings) = sync::dedupe_sync_rows(&[first.clone(), second.clone()]);
    assert_eq!(
        deduped.iter().map(|r| r.roll.clone()).collect::<Vec<_>>(),
        ["B_CAM_A002"]
    );
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("B_CAM_A001"));

    let xml = render(&[first, second]);
    let doc = parse(&xml);
    let (_, video, _) = nav(&doc);
    let clips = clipitems(child(video, "track"));
    assert_eq!(clips.len(), 1);
    assert!(ctext(child(clips[0], "file"), "pathurl").contains("B_CAM_A002"));
}

#[test]
fn dedupe_truncated_reingest_keeps_largest_copy() {
    let mut truncated = camera_row("B_CAM_0068.MXF", "B_CAM", "10:00:00:00");
    truncated.size = "6660554752".into();
    let mut complete = camera_row("B_CAM_0068.MXF", "B_CAM", "10:00:00:00");
    complete.roll = "B_CAM_A002".into();
    complete.size = "22984664112".into();

    let (deduped, warnings) = sync::dedupe_sync_rows(&[truncated, complete]);
    assert_eq!(
        deduped.iter().map(|r| r.roll.clone()).collect::<Vec<_>>(),
        ["B_CAM_A002"]
    );
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("incompleta"));
}
