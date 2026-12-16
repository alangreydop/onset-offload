//! Native camera-report PDF, drawn directly from the report model (the same
//! `data.json` value the HTML report is built from), with no browser involved.

use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};

use printpdf::{
    Color, ColorBits, ColorSpace, Image, ImageFilter, ImageTransform, ImageXObject,
    IndirectFontRef, Mm, PdfDocument, PdfDocumentReference, PdfLayerReference, Point, Polygon,
    PolygonMode, Px, Rgb, WindingOrder,
};
use serde_json::Value;

// Report font (Outfit, SIL OFL — see assets/fonts/Outfit-OFL.txt), embedded in
// the binary. We use an EXTERNAL font, not a printpdf builtin: in printpdf 0.6
// builtin fonts only render on the first page (added pages come out blank), while
// embedded TrueType fonts render on every page.
const OUTFIT_REGULAR: &[u8] = include_bytes!("assets/fonts/Outfit-Regular.ttf");
const OUTFIT_BOLD: &[u8] = include_bytes!("assets/fonts/Outfit-Bold.ttf");

const PAGE_W: f32 = 210.0; // A4 mm (printpdf Mm wraps f32)
const PAGE_H: f32 = 297.0;
const MARGIN: f32 = 15.0;
const CONTENT_W: f32 = PAGE_W - 2.0 * MARGIN;

// Approved palette (same as the HTML report): dark #171717, accent red #b3122b.
fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::Rgb(Rgb::new(
        r as f32 / 255.0,
        g as f32 / 255.0,
        b as f32 / 255.0,
        None,
    ))
}
fn dark() -> Color {
    rgb(23, 23, 23)
}
fn red() -> Color {
    rgb(179, 18, 43)
}
fn white() -> Color {
    rgb(255, 255, 255)
}
fn grey() -> Color {
    rgb(165, 165, 165)
}
fn ink() -> Color {
    rgb(40, 40, 40)
}
fn stripe() -> Color {
    rgb(244, 244, 246)
}

fn str_field(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string()
}

fn join_tokens(v: Option<&Value>) -> String {
    v.and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .map(|x| match x {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                })
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default()
}

fn fill_rect(layer: &PdfLayerReference, x: f32, y: f32, w: f32, h: f32, color: Color) {
    layer.set_fill_color(color);
    layer.add_polygon(Polygon {
        rings: vec![vec![
            (Point::new(Mm(x), Mm(y)), false),
            (Point::new(Mm(x + w), Mm(y)), false),
            (Point::new(Mm(x + w), Mm(y + h)), false),
            (Point::new(Mm(x), Mm(y + h)), false),
        ]],
        mode: PolygonMode::Fill,
        winding_order: WindingOrder::NonZero,
    });
}

fn text(
    layer: &PdfLayerReference,
    s: &str,
    size: f32,
    x: f32,
    y: f32,
    color: Color,
    font: &IndirectFontRef,
) {
    layer.set_fill_color(color);
    layer.use_text(s, size, Mm(x), Mm(y), font);
}

// Clip table columns: (header, x offset from left margin, body font size).
const COLS: [(&str, f32); 7] = [
    ("Clip", 2.0),
    ("Resolution", 62.0),
    ("FPS", 92.0),
    ("Codec", 104.0),
    ("TC", 124.0),
    ("Duration", 150.0),
    ("GB", 172.0),
];

/// The two embedded weights, passed together to keep arg lists small.
struct Fonts<'a> {
    regular: &'a IndirectFontRef,
    bold: &'a IndirectFontRef,
}

/// Render the approved-design camera report PDF from the report model.
pub fn render_report_pdf(report: &Value, pdf_path: &Path) -> Result<(), String> {
    let title = report
        .get("reportName")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| {
            format!(
                "{} {}",
                str_field(report, "camera"),
                str_field(report, "roll")
            )
        });

    let (doc, page1, layer1) = PdfDocument::new(&title, Mm(PAGE_W), Mm(PAGE_H), "Report");
    let font = doc
        .add_external_font(OUTFIT_REGULAR)
        .map_err(|e| e.to_string())?;
    let bold = doc
        .add_external_font(OUTFIT_BOLD)
        .map_err(|e| e.to_string())?;
    let mut layer = doc.get_page(page1).get_layer(layer1);

    // --- Header banner (dark) ---
    let banner_h = 42.0;
    let banner_y = PAGE_H - MARGIN - banner_h;
    fill_rect(&layer, MARGIN, banner_y, CONTENT_W, banner_h, dark());
    text(
        &layer,
        &title,
        19.0,
        MARGIN + 5.0,
        banner_y + 30.0,
        white(),
        &bold,
    );
    let header_lines = [
        format!("Project: {}", str_field(report, "project")),
        format!(
            "Shootday: {} · Camera: {} · Roll: {}",
            str_field(report, "shootday"),
            str_field(report, "camera"),
            str_field(report, "roll")
        ),
        format!("Source: {}", str_field(report, "sourcePath")),
        format!(
            "Generated: {} · Tool: {} {}",
            str_field(report, "createdAt"),
            str_field(report, "app"),
            str_field(report, "version")
        ),
    ];
    let mut hy = banner_y + 21.0;
    for line in header_lines {
        text(&layer, &line, 8.5, MARGIN + 5.0, hy, grey(), &font);
        hy -= 5.0;
    }

    // --- Stat cards ---
    let summary = report.get("summary").cloned().unwrap_or(Value::Null);
    let clip_count = summary
        .get("clipCount")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let stats = [
        (clip_count.to_string(), "clips"),
        (str_field(&summary, "totalDurationText"), "duration"),
        (
            format!(
                "{:.2} GB",
                summary
                    .get("totalSizeGB")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0)
            ),
            "media size",
        ),
        (join_tokens(summary.get("resolutions")), "resolution"),
    ];
    let gap = 4.0;
    let card_w = (CONTENT_W - 3.0 * gap) / 4.0;
    let card_h = 17.0;
    let card_y = banner_y - 7.0 - card_h;
    for (i, (value, label)) in stats.iter().enumerate() {
        let cx = MARGIN + i as f32 * (card_w + gap);
        fill_rect(&layer, cx, card_y, card_w, card_h, dark());
        text(&layer, value, 13.0, cx + 4.0, card_y + 9.5, white(), &bold);
        text(&layer, label, 7.5, cx + 4.0, card_y + 3.5, grey(), &font);
    }

    // --- Summary heading + table ---
    let mut y = card_y - 11.0;
    text(&layer, "Summary", 13.0, MARGIN, y, red(), &bold);
    y -= 7.0;

    let header_row_h = 7.0;
    let row_h = 6.2;
    let draw_table_header = |layer: &PdfLayerReference, y: f32| {
        fill_rect(layer, MARGIN, y - 1.5, CONTENT_W, header_row_h, red());
        for (label, dx) in COLS {
            text(layer, label, 8.0, MARGIN + dx, y + 1.0, white(), &bold);
        }
    };
    draw_table_header(&layer, y);
    y -= header_row_h;

    if let Some(media) = report.get("media").and_then(|v| v.as_array()) {
        for (idx, clip) in media.iter().enumerate() {
            if y < MARGIN + row_h {
                let (page, lyr) = doc.add_page(Mm(PAGE_W), Mm(PAGE_H), "Report");
                layer = doc.get_page(page).get_layer(lyr);
                y = PAGE_H - MARGIN;
                draw_table_header(&layer, y);
                y -= header_row_h;
            }
            if idx % 2 == 1 {
                fill_rect(&layer, MARGIN, y - 1.3, CONTENT_W, row_h, stripe());
            }
            let cs = |k: &str| str_field(clip, k);
            let alias = cs("clipAlias");
            let name = if alias.is_empty() {
                cs("filename")
            } else {
                alias
            };
            let gb = clip.get("sizeGB").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let cells = [
                name,
                cs("resolution"),
                cs("fpsText"),
                cs("codec"),
                cs("timecode"),
                cs("durationText"),
                format!("{gb:.2}"),
            ];
            for (i, (_, dx)) in COLS.iter().enumerate() {
                text(&layer, &cells[i], 7.5, MARGIN + dx, y + 0.6, ink(), &font);
            }
            y -= row_h;
        }
    }

    // Per-clip detail cards (approved pages 2+): 3 thumbnails + metadata + tags.
    render_clip_cards(
        &doc,
        report,
        &Fonts {
            regular: &font,
            bold: &bold,
        },
    );

    let file = File::create(pdf_path).map_err(|e| format!("no puedo crear el PDF: {e}"))?;
    doc.save(&mut BufWriter::new(file))
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn new_page_layer(doc: &PdfDocumentReference) -> PdfLayerReference {
    let (page, layer) = doc.add_page(Mm(PAGE_W), Mm(PAGE_H), "Clips");
    doc.get_page(page).get_layer(layer)
}

/// Embed a JPEG thumbnail with its top-left at (x, top), scaled to `target_w` mm.
/// Returns the rendered height (mm), or None if the file is missing/undecodable.
fn embed_thumb(
    layer: &PdfLayerReference,
    path: &Path,
    x: f32,
    top: f32,
    target_w: f32,
) -> Option<f32> {
    let bytes = std::fs::read(path).ok()?;
    // Decode only to learn the pixel size; embed the ORIGINAL compressed JPEG via
    // DCTDecode so the PDF stays small (~MBs, like the approved one) instead of
    // embedding raw bitmaps (which ballooned a 31-clip report to 144 MB).
    let (pw, ph) = {
        let img = printpdf::image_crate::load_from_memory(&bytes).ok()?;
        (img.width(), img.height())
    };
    if pw == 0 || ph == 0 {
        return None;
    }
    let dpi = 300.0_f32;
    let scale = target_w * dpi / 25.4 / pw as f32;
    let h_mm = target_w * ph as f32 / pw as f32;
    let xobj = ImageXObject {
        width: Px(pw as usize),
        height: Px(ph as usize),
        color_space: ColorSpace::Rgb,
        bits_per_component: ColorBits::Bit8,
        interpolate: true,
        image_data: bytes,
        image_filter: Some(ImageFilter::DCT),
        clipping_bbox: None,
    };
    Image::from(xobj).add_to_layer(
        layer.clone(),
        ImageTransform {
            translate_x: Some(Mm(x)),
            translate_y: Some(Mm(top - h_mm)),
            rotate: None,
            scale_x: Some(scale),
            scale_y: Some(scale),
            dpi: Some(dpi),
        },
    );
    Some(h_mm)
}

/// Per-clip detail cards, 2x2 per page, reproducing the approved layout.
fn render_clip_cards(doc: &PdfDocumentReference, report: &Value, fonts: &Fonts) {
    let media = match report.get("media").and_then(|v| v.as_array()) {
        Some(m) if !m.is_empty() => m,
        _ => return,
    };
    let output_dir = report
        .get("outputPath")
        .and_then(|v| v.as_str())
        .map(PathBuf::from);

    let col_gap = 8.0;
    let row_gap = 6.0;
    let card_w = (CONTENT_W - col_gap) / 2.0;
    let card_h = 122.0;
    let cols_x = [MARGIN, MARGIN + card_w + col_gap];
    let rows_top = [PAGE_H - MARGIN, PAGE_H - MARGIN - card_h - row_gap];

    let mut layer = new_page_layer(doc);
    for (idx, clip) in media.iter().enumerate() {
        let slot = idx % 4;
        if idx > 0 && slot == 0 {
            layer = new_page_layer(doc);
        }
        draw_card(
            &layer,
            clip,
            cols_x[slot % 2],
            rows_top[slot / 2],
            card_w,
            output_dir.as_deref(),
            fonts,
        );
    }
}

fn draw_card(
    layer: &PdfLayerReference,
    clip: &Value,
    cx: f32,
    ctop: f32,
    card_w: f32,
    output_dir: Option<&Path>,
    fonts: &Fonts,
) {
    let cs = |k: &str| str_field(clip, k);

    let gap = 3.0;
    let thumb_w = (card_w - 2.0 * gap) / 3.0;
    // Estimate the thumbnail strip height from the clip aspect so the text below
    // can be laid out first. Text MUST be drawn before the images: in printpdf
    // 0.6 a `use_text` issued after an embedded image on the same layer does not
    // render, so thumbnails are painted last (see the end of this fn).
    let cw = clip
        .get("width")
        .and_then(|v| v.as_f64())
        .unwrap_or(16.0)
        .max(1.0);
    let ch = clip.get("height").and_then(|v| v.as_f64()).unwrap_or(9.0);
    let thumb_h = (thumb_w as f64 * ch / cw) as f32;

    // --- Clip name ---
    let mut y = ctop - thumb_h - 5.0;
    let name = {
        let f = cs("filename");
        if f.is_empty() {
            cs("clipAlias")
        } else {
            f
        }
    };
    text(layer, &name, 11.0, cx, y, dark(), fonts.bold);
    y -= 6.0;

    // --- Metadata rows ---
    let duration = match (cs("durationText"), cs("frameCount")) {
        (d, f) if !d.is_empty() && !f.is_empty() => format!("{d} / {f} frames"),
        (d, _) => d,
    };
    let audio = match (
        clip.get("audioChannels").and_then(|v| v.as_u64()),
        clip.get("audioBits").and_then(|v| v.as_u64()),
    ) {
        (Some(ch), Some(bits)) => format!("{ch} ch / {} Hz / {bits} bit", cs("audioSampleRate")),
        _ => String::new(),
    };
    let rows = [
        ("Clip Alias", cs("clipAlias")),
        ("Reel Name", cs("reelName")),
        ("Resolution", cs("resolution")),
        ("FPS", cs("fpsText")),
        ("Duration", duration),
        ("Timecode", cs("timecode")),
        ("Codec", cs("codec")),
        ("Audio", audio),
        ("Path", cs("relativePath")),
    ];
    for (label, value) in rows {
        if value.is_empty() {
            continue;
        }
        text(layer, label, 7.0, cx, y, grey(), fonts.regular);
        text(layer, &value, 7.0, cx + 22.0, y, ink(), fonts.regular);
        y -= 4.3;
    }

    // --- Color/codec tag pills ---
    y -= 1.5;
    let mut px = cx;
    for tag in [cs("profile"), cs("pixFmt"), cs("colorSpace")] {
        if tag.is_empty() {
            continue;
        }
        let w = tag.len() as f32 * 1.35 + 4.0;
        fill_rect(layer, px, y - 1.2, w, 4.6, stripe());
        text(layer, &tag, 6.5, px + 2.0, y, red(), fonts.regular);
        px += w + 2.5;
    }

    // --- Thumbnails LAST (text issued after an embedded image won't render in
    // printpdf 0.6, so all text above is painted before these). ---
    if let (Some(dir), Some(thumbs)) = (
        output_dir,
        clip.get("thumbnails").and_then(|v| v.as_array()),
    ) {
        for (i, t) in thumbs.iter().take(3).enumerate() {
            if let Some(rel) = t.as_str() {
                let tx = cx + i as f32 * (thumb_w + gap);
                embed_thumb(layer, &dir.join(rel), tx, ctop, thumb_w);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> Value {
        json!({
            "project": "Proyecto", "shootday": "20260613_EP101_Day03_MU",
            "camera": "B_CAM", "roll": "B_CAM_A001", "reportName": "20260613_EP101_Day03_MU_B_CAM_A001",
            "sourcePath": "/Volumes/EXT SSD1", "createdAt": "2026-06-13T17:00:00+01:00",
            "mediaCount": 1,
            "summary": {"clipCount": 1, "totalDurationText": "00:24:02", "totalSizeGB": 46.02,
                        "codecs": ["h264"], "resolutions": ["3840x2160"], "fps": ["25"]},
            "media": [{"clipAlias": "B_CAM_0072.MXF", "timecode": "18:28:39:11",
                       "durationText": "00:01:22", "resolution": "3840x2160", "codec": "h264",
                       "fpsText": "25", "sizeGB": 2.628}]
        })
    }

    #[test]
    fn renders_a_valid_pdf_from_the_model() {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("r.pdf");
        render_report_pdf(&sample(), &out).unwrap();
        let bytes = std::fs::read(&out).unwrap();
        assert!(bytes.starts_with(b"%PDF"), "not a PDF");
        assert!(
            bytes.len() > 800,
            "PDF suspiciously small: {} bytes",
            bytes.len()
        );
    }

    #[test]
    fn paginates_many_clips_without_panicking() {
        let mut media = Vec::new();
        for i in 0..120 {
            media.push(json!({
                "clipAlias": format!("CLIP_{i:04}"), "timecode": "01:00:00:00",
                "durationText": "00:00:10", "resolution": "1920x1080", "codec": "h264",
                "fpsText": "25", "sizeGB": 0.1
            }));
        }
        let report = json!({"project": "P", "shootday": "D", "camera": "C", "roll": "R",
                            "reportName": "R", "summary": {"clipCount": 120}, "media": media});
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("big.pdf");
        render_report_pdf(&report, &out).unwrap();
        assert!(std::fs::read(&out).unwrap().starts_with(b"%PDF"));
    }

    #[test]
    fn handles_missing_fields_without_panicking() {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("empty.pdf");
        render_report_pdf(&json!({}), &out).unwrap();
        assert!(std::fs::read(&out).unwrap().starts_with(b"%PDF"));
    }
}
